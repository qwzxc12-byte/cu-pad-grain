"""Contrast-normalized Cu centreline evidence for D4-averaged native fields."""
import numpy as np
import torch
from torch import nn
from torch.nn import functional as F

from grain_links import block


class CuContours(nn.Module):
    def __init__(self):
        super().__init__()
        self.enc1 = block(8, 32)
        self.enc2 = block(32, 48)
        self.enc3 = block(48, 80)
        self.enc4 = block(80, 112)
        self.bottleneck = block(112, 112)
        self.up3 = block(112+80, 80)
        self.up2 = block(80+48, 48)
        self.up1 = block(48+32, 32)
        self.out = nn.Sequential(nn.Conv2d(32, 24, 3, padding=1), nn.SiLU(), nn.Conv2d(24, 3, 1))

    @staticmethod
    def inputs(gray):
        # Measure contrast in the original field. Every denominator includes a
        # gray-level floor so uniform areas do not amplify sensor noise.
        x = (gray-127.5)/32.
        def window(a, d):
            return F.avg_pool2d(a, d, 1, d//2, count_include_pad=False)
        bands = [x, x-window(x, 3)]
        for span in (5, 11, 21):
            # Separable local mean and second moment.
            a = torch.cat((x, x.square()), 1)
            a = F.avg_pool2d(a, (1, span), 1, (0, span//2), count_include_pad=False)
            u, v = F.avg_pool2d(a, (span, 1), 1, (span//2, 0), count_include_pad=False).chunk(2, 1)
            sd = ((v-u.square()).clamp_min(0.) + (2.5/32.)**2).sqrt()
            bands.extend(((x-u)/sd, torch.log(sd)))
        return torch.cat(bands, 1)

    def forward(self, gray):
        a = self.enc1(self.inputs(gray))
        b = self.enc2(F.max_pool2d(a, 2))
        c = self.enc3(F.max_pool2d(b, 2))
        d = self.enc4(F.max_pool2d(c, 2))
        d = d + self.bottleneck(d)
        def up(high, low):
            return torch.cat((F.interpolate(high, scale_factor=2, mode="bilinear", align_corners=False), low), 1)
        c = self.up3(up(d, c))
        b = self.up2(up(c, b))
        return self.out(self.up1(up(b, a)))


@torch.inference_mode()
def contours(model, raw, tile=480):
    if raw.dtype != np.uint8 or raw.ndim != 2 or not raw.size or tile < 8 or tile % 8:
        raise ValueError("Expected one 8-bit image and a tile size divisible by eight")
    device = next(model.parameters()).device
    model.eval()
    halo = 96
    def predict(src):
        h, w = src.shape
        image = np.pad(src, ((0, -h % 8), (0, -w % 8)), mode="edge")
        dest = np.empty((h, w), np.float32)
        for y in range(0, h, tile):
            for x in range(0, w, tile):
                y0, x0 = max(y-halo, 0), max(x-halo, 0)
                y1, x1 = min(y+tile, h), min(x+tile, w)
                patch = np.ascontiguousarray(image[y0:y1+halo, x0:x1+halo])
                tensor = torch.from_numpy(patch).to(device=device, dtype=torch.float32)[None, None]
                values = model(tensor)[0, 0, y-y0:y1-y0, x-x0:x1-x0].sigmoid()
                dest[y:y1, x:x1] = values.cpu().numpy()
        return dest
    total = np.zeros(raw.shape, np.float64)
    with torch.backends.cudnn.flags(enabled=True, benchmark=False, deterministic=True,
                                    allow_tf32=torch.backends.cudnn.allow_tf32):
        for flip in (1, -1):
            for turns in range(4):
                view = np.rot90(raw[:, ::flip], turns)
                total += np.rot90(predict(view), -turns)[:, ::flip]
    if not np.isfinite(total).all():
        raise ValueError("Invalid contour probabilities")
    return (total*.125).astype(np.float32)
