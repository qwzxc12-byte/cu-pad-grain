"""Alternative boundary networks for the 192 px experiment.

Every model takes a gray image in [0, 1] shaped (N, 1, H, W) with H and W divisible by 32 and returns a
boundary probability map of the same size. Each model names its logit heads final_conv (full resolution),
sideout2 (1/2) and sideout3 (1/4) so the DS deep-supervision objective and the training hooks apply unchanged.
"""
import torch
from torch import nn
from torch.nn import functional as F
from torchvision import models

IMAGENET_MEAN = (0.485, 0.456, 0.406)
IMAGENET_STD = (0.229, 0.224, 0.225)


def block(in_channels, out_channels):
    """Two 3x3 convolutions with GroupNorm, which behaves the same in train and eval mode."""
    return nn.Sequential(
        nn.Conv2d(in_channels, out_channels, 3, padding=1, bias=False), nn.GroupNorm(8, out_channels), nn.ReLU(inplace=True),
        nn.Conv2d(out_channels, out_channels, 3, padding=1, bias=False), nn.GroupNorm(8, out_channels), nn.ReLU(inplace=True),
    )


class Up(nn.Module):
    def __init__(self, in_channels, skip_channels, out_channels):
        super().__init__()
        self.conv = block(in_channels + skip_channels, out_channels)

    def forward(self, x, skip):
        x = F.interpolate(x, size=skip.shape[-2:], mode="bilinear", align_corners=False)
        return self.conv(torch.cat((x, skip), dim=1))


def fuse(gray, full, side2, side3):
    """The DS probability fusion of the full-resolution and two deep-supervision outputs."""
    size = gray.shape[-2:]
    side2 = F.interpolate(side2, size=size, mode="bilinear", align_corners=False)
    side3 = F.interpolate(side3, size=size, mode="bilinear", align_corners=False)
    return (full.sigmoid() + 0.5 * side2.sigmoid() + 0.25 * side3.sigmoid()) / 1.75


class EncoderUNet(nn.Module):
    """U-Net decoder on an ImageNet encoder, with full- and half-resolution stems for one-pixel boundaries."""

    def __init__(self, encoder, pretrained):
        super().__init__()
        self.encoder_name = encoder
        if encoder == "resnet34":
            net = models.resnet34(weights=models.ResNet34_Weights.IMAGENET1K_V1 if pretrained else None)
            self.encoder = nn.ModuleList([
                nn.Sequential(net.maxpool, net.layer1),  # 1/4, 64 (input is the stride-2 stem below)
                net.layer2, net.layer3, net.layer4])     # 1/8 128, 1/16 256, 1/32 512
            self.encoder_stem = nn.Sequential(net.conv1, net.bn1, net.relu)  # 1/2, 64
            widths = (64, 128, 256, 512)
            stem_width = 64
        elif encoder == "convnext_tiny":
            net = models.convnext_tiny(weights=models.ConvNeXt_Tiny_Weights.IMAGENET1K_V1 if pretrained else None)
            f = net.features
            self.encoder = nn.ModuleList([
                nn.Sequential(f[0], f[1]), nn.Sequential(f[2], f[3]), nn.Sequential(f[4], f[5]), nn.Sequential(f[6], f[7])])
            self.encoder_stem = None  # ConvNeXt starts at 1/4; the half-resolution stem below supplies 1/2
            widths = (96, 192, 384, 768)
            stem_width = 0
        else:
            raise ValueError(f"Unknown encoder {encoder}")
        self.full_stem = block(1, 32)
        self.half_stem = nn.Sequential(nn.Conv2d(32, 64, 3, stride=2, padding=1, bias=False), nn.GroupNorm(8, 64),
                                       nn.ReLU(inplace=True), block(64, 64))
        self.up4 = Up(widths[3], widths[2], 256)
        self.up3 = Up(256, widths[1], 128)
        self.up2 = Up(128, widths[0], 96)
        self.up1 = Up(96, 64 + stem_width, 64)
        self.up0 = Up(64, 32, 32)
        self.sideout3 = nn.Conv2d(96, 1, 1)
        self.sideout2 = nn.Conv2d(64, 1, 1)
        self.final_conv = nn.Conv2d(32, 1, 1)
        self.register_buffer("mean", torch.tensor(IMAGENET_MEAN).view(1, 3, 1, 1), persistent=False)
        self.register_buffer("std", torch.tensor(IMAGENET_STD).view(1, 3, 1, 1), persistent=False)

    def encoder_parameters(self):
        modules = [self.encoder] + ([self.encoder_stem] if self.encoder_stem is not None else [])
        return [p for m in modules for p in m.parameters()]

    def forward(self, gray):
        rgb = (gray.expand(-1, 3, -1, -1) - self.mean) / self.std
        full = self.full_stem(gray)
        half = self.half_stem(full)
        if self.encoder_stem is not None:
            stem = self.encoder_stem(rgb)
            x = stem
            half = torch.cat((half, stem), dim=1)
        else:
            x = rgb
        skips = []
        for stage in self.encoder:
            x = stage(x)
            skips.append(x)
        x = self.up4(skips[3], skips[2])
        x = self.up3(x, skips[1])
        quarter = self.up2(x, skips[0])
        halfres = self.up1(quarter, half)
        fullres = self.up0(halfres, full)
        return fuse(gray, self.final_conv(fullres), self.sideout2(halfres), self.sideout3(quarter))


class HEDVGG(nn.Module):
    """HED-style edge network on the released DS VGG19 encoder: one side output per stage, learned fusion."""

    def __init__(self, ds_encoder_state=None):
        super().__init__()
        from grain_zpr19 import convolution_stack
        widths, depths = (64, 128, 256, 512, 512), (2, 2, 4, 4, 4)
        previous = 3
        for level, (width, depth) in enumerate(zip(widths, depths), start=1):
            self.add_module(f"encoderconv{level}", convolution_stack(previous, width, depth))
            previous = width
        if ds_encoder_state is not None:
            self.load_state_dict(ds_encoder_state, strict=False)
        self.side = nn.ModuleList([nn.Conv2d(w, 1, 1) for w in widths])
        # Stage 1 is full resolution, stage 2 is 1/2 and stage 3 is 1/4: reuse them as the deep-supervision heads.
        self.final_conv = nn.Conv2d(5, 1, 1)
        nn.init.constant_(self.final_conv.weight, 0.2)
        nn.init.zeros_(self.final_conv.bias)

    @property
    def sideout2(self):
        return self.side[1]

    @property
    def sideout3(self):
        return self.side[2]

    def encoder_parameters(self):
        return [p for level in range(1, 6) for p in getattr(self, f"encoderconv{level}").parameters()]

    def forward(self, gray):
        x = gray.expand(-1, 3, -1, -1)
        size = gray.shape[-2:]
        sides = []
        for level in range(1, 6):
            if level > 1:
                x = F.max_pool2d(x, 2)
            x = getattr(self, f"encoderconv{level}")(x)
            sides.append(F.interpolate(self.side[level - 1](x), size=size, mode="bilinear", align_corners=False))
        fused = self.final_conv(torch.cat(sides, dim=1))
        return (fused.sigmoid() + 0.5 * sides[1].sigmoid() + 0.25 * sides[2].sigmoid()) / 1.75


def build(name, pretrained=True):
    if name == "resnet34-unet":
        return EncoderUNet("resnet34", pretrained)
    if name == "convnext-unet":
        return EncoderUNet("convnext_tiny", pretrained)
    if name == "hed-vgg19":
        state = None
        if pretrained:
            from common192 import WEIGHTS
            raw = torch.load(WEIGHTS / "DS.pt", weights_only=True, map_location="cpu")
            state = {k: v for k, v in raw.items() if k.startswith("encoderconv")}
        return HEDVGG(state)
    raise ValueError(f"Unknown architecture {name}")


def load(path, device="cuda"):
    state = torch.load(path, weights_only=True, map_location="cpu")
    model = build(state["architecture"].split(":", 1)[1], pretrained=False)
    model.load_state_dict(state["state_dict"], strict=True)
    return model.eval().to(device), float(state.get("threshold", 0.65))
