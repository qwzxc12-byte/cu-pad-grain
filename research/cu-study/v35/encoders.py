"""A controlled public-prior comparison. No remote weight resolution."""
from pathlib import Path
import sys
sys.path.insert(0,str(Path(__file__).resolve().parents[1]))
from common import *
from learn import build,reload
from models import block,layer,resize,nn,torch,F

COCO=Path.home()/".cache/torch/hub/checkpoints/fasterrcnn_resnet50_fpn_v2_coco-dd69338a.pth"
COCO_HASH="dd69338a24b8d7381807e247652bdc356325bcbaf1cd3e092e00e0a1a58706bf"


class COCOEncoder(nn.Module):
    """All COCO arms share this ResNet-50 U-Net. Detection FPN and heads are never imported."""
    def __init__(self):
        super().__init__()
        from torchvision import models
        self.body=models.resnet50(weights=None)
        del self.body.fc
        self.full=block(1,24)
        self.project=nn.ModuleList(layer(c,b,1) for c,b in zip([64,256,512,1024,2048],[32,48,64,96,128]))
        self.up=nn.ModuleList(block(a+b,c) for a,b,c in [(128,96,96),(96,64,64),(64,48,48),(48,32,32),(32,24,24)])
        self.head=nn.Conv2d(24,1,1)
        self.register_buffer("mu",torch.tensor([.485,.456,.406]).reshape(1,3,1,1),persistent=False)
        self.register_buffer("sigma",torch.tensor([.229,.224,.225]).reshape(1,3,1,1),persistent=False)
    def forward(self,gray):
        net=self.body
        x=(gray.repeat(1,3,1,1)-self.mu)/self.sigma
        h=net.relu(net.bn1(net.conv1(x)))
        v=[h,net.layer1(net.maxpool(h))]
        for stage in [net.layer2,net.layer3,net.layer4]:v.append(stage(v[-1]))
        features=[self.full(gray)]+[op(x) for op,x in zip(self.project,v,strict=True)]
        out=features.pop()
        for op,x in zip(self.up,reversed(features),strict=True):
            out=op(torch.cat([x,resize(out,x)],dim=1))
        return self.head(out).sigmoid()


def public_init(model):
    if not COCO.is_file() or sha(COCO)!=COCO_HASH:
        raise ValueError("Local public COCO weights unavailable or different. No network fallback.")
    from torchvision.models.detection import FasterRCNN_ResNet50_FPN_V2_Weights as Weights
    assert Weights.COCO_V1.url=="https://download.pytorch.org/models/"+COCO.name
    state=reload(COCO)
    trunk={k.removeprefix("backbone.body."):t for k,t in state.items() if k.startswith("backbone.body.")}
    if set(trunk)!=set(model.body.state_dict()):raise ValueError("COCO backbone mismatch")
    model.body.load_state_dict(trunk,strict=True)
    return len(trunk)


def build35(arch):
    if arch=="r50":return COCOEncoder()
    return build(arch)


def prefixes(arch):
    if arch=="r50":return ("body.",)
    if arch=="ds":return ("encoderconv","bottleneck.")
    if arch=="segformer":return ("stages.",)
    if arch in ["convnext","resnet"]:return ("encoder.","encoder_stem.")
    return ("enc.","mid.")


def transfer(model,arch,weights,only_encoder):
    if not only_encoder:
        model.load_state_dict(weights,strict=True)
        return sum(t.numel() for t in model.parameters())
    expected=model.state_dict()
    names=[n for n in expected if n.startswith(prefixes(arch))]
    if not names:raise ValueError(arch)
    for k in names:expected[k]=weights[k]
    model.load_state_dict(expected,strict=True)
    return sum(t.numel() for k,t in model.named_parameters() if k in names)


def feature_layer(m,arch):
    if arch=="ds":return m.encoderconv3
    if arch=="r50":return m.body.layer2
    if arch=="segformer":return m.stages[1]
    if arch in ("convnext","resnet"):return m.encoder[1]
    return m.enc[2]


def init_prior(arch):
    m=build35(arch)
    if arch=="r50":public_init(m)
    return m
