"""Native-resolution S4 adapter for the locally available USTB MatSAM grain notebook."""

import hashlib
import importlib.util
from pathlib import Path
import shutil
import sys
from types import MethodType
import zipfile

import cv2
import numpy as np
from PIL import Image
from skimage import morphology
from skimage.measure import label
import torch

from grain_nn import json_write


def box_area(boxes):
    boxes = boxes.float()
    return (boxes[:,2]-boxes[:,0])*(boxes[:,3]-boxes[:,1])


def batched_nms(boxes, scores, groups, iou_threshold):
    """Perform the notebook's box NMS on the CPU when torchvision is unavailable."""
    b = boxes.detach().cpu().numpy().astype(np.float32)
    g = groups.detach().cpu().numpy()
    order = np.argsort(-scores.detach().cpu().numpy(),kind="stable")
    area = (b[:,2]-b[:,0])*(b[:,3]-b[:,1])
    keep = []
    while order.size:
        i, rest = order[0], order[1:]
        keep.append(i)
        intersection = np.maximum(0,np.minimum(b[i,2:],b[rest,2:])-np.maximum(b[i,:2],b[rest,:2])).prod(axis=1)
        union = area[i]+area[rest]-intersection
        iou = np.divide(intersection,union,out=np.zeros_like(intersection),where=union>0)
        order = rest[(g[i]!=g[rest]) | (iou<=iou_threshold)]
    return torch.as_tensor(keep, dtype=torch.long, device=boxes.device)


def to_pil_image(array):
    return Image.fromarray(array)


def resize(image, size):
    return image.resize((size[1],size[0]),Image.Resampling.BILINEAR)


def components(image, min_size):
    ids = label(image)
    sizes = np.bincount(ids.ravel())
    return (ids>0)&(sizes[ids]>=min_size)


def points(image):
    h,w = image.shape[:2]
    edges = components(cv2.Canny(image,80,130),15)
    thick = morphology.dilation(edges,footprint=np.ones((5,5),bool))
    contours,_ = cv2.findContours(thick.astype(np.uint8),cv2.RETR_TREE,cv2.CHAIN_APPROX_TC89_KCOS)
    axis = (np.arange(32) + .5) / 32
    px,py = np.meshgrid(axis,axis)
    grid = np.stack((px.ravel(),py.ravel()),axis=1)
    centroids = []
    for contour in contours:
        moments = cv2.moments(contour)
        if moments["m00"]:
            centroids.append((moments["m10"]/moments["m00"]/w, moments["m01"]/moments["m00"]/h))
    return np.concatenate((grid,np.asarray(centroids).reshape(-1,2)))


def grain_edges(masks, gray, roi):
    combined = np.zeros_like(roi)
    all_contours = np.zeros_like(roi)
    area_accepted = 0
    for item in masks:
        segment = item["segmentation"]
        walls = cv2.Laplacian(segment.astype(np.uint8)*255,cv2.CV_8U)
        all_contours |= walls != 0
        if segment.sum() <= 25000:
            area_accepted += 1
            combined |= components(walls,50)
    skeleton = morphology.skeletonize(combined,method="lee")
    joined = morphology.dilation(components(skeleton,200),footprint=np.ones((5,5),bool))
    joined = morphology.erosion(joined,footprint=np.ones((3,3),bool))
    notebook = morphology.skeletonize(components(joined,200),method="lee") & roi
    outlines = morphology.skeletonize(all_contours, method="lee") & roi
    info = {"sam_masks":len(masks), "area_accepted":area_accepted, "pre_pruning_pixels":int((all_contours & roi).sum()),
            "after_50px_filter":int((combined & roi).sum()), "notebook_skeleton":int(notebook.sum()),
            "outlines":int(outlines.sum())}
    return {"matsam-fp32":notebook, "matsam-contours-fp32":outlines}, info


def load_detector(project,run):
    upstream=project/"target/matsam-code/utils/segment_anything_"
    weights=project/"target/matsam-models/sam_vit_h_4b8939.pth"
    if not zipfile.is_zipfile(weights):
        raise ValueError("MatSAM requires a complete SAM ViT-H checkpoint")
    # Use a private copy to leave the upstream source intact.
    private=run/"runtime"
    shutil.copytree(upstream,private/"segment_anything_",ignore=shutil.ignore_patterns("__pycache__"))
    if importlib.util.find_spec("torchvision") is None:
        for file,original,replacement in [
            ("automatic_mask_generator.py","from torchvision.ops.boxes import batched_nms, box_area","from grain_matsam_inference import batched_nms, box_area"),
            ("utils/transforms.py","from torchvision.transforms.functional import resize, to_pil_image","from grain_matsam_inference import resize, to_pil_image")]:
            path=private/"segment_anything_"/file
            text=path.read_text(encoding="utf8")
            if original not in text:
                raise RuntimeError("Unexpected MatSAM runtime import")
            path.write_text(text.replace(original,replacement),encoding="utf8")
    sys.path.insert(0,str(private))
    from segment_anything_ import sam_model_registry, SamAutomaticMaskGenerator
    from segment_anything_.modeling.image_encoder import add_decomposed_rel_pos
    with torch.device("meta"):
        model=sam_model_registry["vit_h"]()
    state=torch.load(weights,weights_only=True,map_location="cpu",mmap=True)
    model.load_state_dict(state,assign=True,strict=True)
    del state
    model.pixel_mean=torch.tensor([123.675,116.28,103.53]).view(3,1,1)
    model.pixel_std=torch.tensor([58.395,57.12,57.375]).view(3,1,1)
    model.prompt_encoder.to("cuda")
    model.mask_decoder.to("cuda")
    model.pixel_mean=model.pixel_mean.to("cuda")
    model.pixel_std=model.pixel_std.to("cuda")
    model.eval()

    # Split global attention across heads to bound peak memory on a 6 GB GPU.
    def global_attention(layer, x):
        batch,h,w,width=x.shape
        seq=h*w
        heads=layer.num_heads
        packed=layer.qkv(x).reshape(batch,seq,3,heads,-1).permute(2,0,3,1,4)
        q,k,v=packed.reshape(3,batch*heads,seq,-1).unbind(0)
        output=torch.empty_like(v)
        for i in range(q.shape[0]):
            query=q[i:i+1]
            logits=(query*layer.scale) @ k[i:i+1].transpose(-1,-2)
            if layer.use_rel_pos:
                logits=add_decomposed_rel_pos(logits,query,layer.rel_pos_h,layer.rel_pos_w,(h,w),(h,w))
            output[i:i+1]=logits.softmax(-1) @ v[i:i+1]
        return layer.proj(output.reshape(batch,heads,h,w,-1).permute(0,2,3,1,4).reshape(batch,h,w,width))
    for block in model.image_encoder.blocks:
        if block.window_size==0:
            block.attn.forward=MethodType(global_attention,block.attn)
    # Keep the original FP32 weights mapped on the host; only one encoder block needs to fit in VRAM.
    def gpu_block(module, value):
        params = {name: p.to("cuda") for name,p in module.named_parameters()}
        params.update({name: b.to("cuda") for name,b in module.named_buffers()})
        return torch.func.functional_call(module, params, (value,), strict=True)

    def stream_encoder(encoder, image):
        value = gpu_block(encoder.patch_embed, image)
        if encoder.pos_embed is not None:
            value = value + encoder.pos_embed.to("cuda")
        for block in encoder.blocks:
            value = gpu_block(block, value)
        features = gpu_block(encoder.neck, value.permute(0,3,1,2))
        if not torch.isfinite(features).all():
            raise RuntimeError("Nonfinite SAM image embedding")
        return features
    model.image_encoder.forward = MethodType(stream_encoder,model.image_encoder)
    quality=[]
    def observe_quality(module,args,output):
        predictions=output[1].detach()
        if not torch.isfinite(predictions).all():
            raise RuntimeError("Nonfinite SAM predicted IoU")
        quality.append(predictions.max())
    model.mask_decoder.register_forward_hook(observe_quality)
    with weights.open("rb") as f:
        digest=hashlib.file_digest(f,"sha256").hexdigest()
    json_write(run/"configuration.json",{"model":"SAM ViT-H, MatSAM grain notebook", "sha256":digest,
        "n_per_side":32,"iou":0.90,"stability":0.92,"box_nms":0.8,"crop_layers":0,
        "points_per_batch":8,"encoder":"FP32 block streaming with per-head global attention","decoder":"FP32",
        "output":"notebook final skeleton before display dilation, masked to Cu ROI",
        "rectangular_inputs":"centroid x/width, y/height"})
    def detect(gray,roi):
        image=np.repeat(gray[:,:,None],3,axis=2)
        gen=SamAutomaticMaskGenerator(model=model,points_per_side=None,point_grids=[points(image)],
            pred_iou_thresh=.90,crop_n_layers=0,crop_n_points_downscale_factor=3,
            box_nms_thresh=.80,crop_nms_thresh=.80,stability_score_thresh=.92,
            points_per_batch=8,min_mask_region_area=0)
        with torch.inference_mode():
            masks=gen.generate(image)
        outputs,info = grain_edges(masks,gray,roi)
        info["max_predicted_iou"] = float(torch.stack(quality).max()) if quality else None
        quality.clear()
        return outputs,info
    return detect
