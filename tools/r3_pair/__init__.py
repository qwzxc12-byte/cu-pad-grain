"""R3 Phase 6 region-pair merge for Cu grain maps: segment(prob, image, roi) -> uint32 grain ids.

The packaged model (pair-lr-ds-fold0.json) is the fold-0 logistic pair model of the accepted Phase 6 candidate
(DS U-Net fold 0 + region-pair merge, stop 0.4). It was trained on R3 DS U-Net probability maps only.
"""
from .model import default_model, load_model, segment

__all__ = ["default_model", "load_model", "segment"]
