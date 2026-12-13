"""Local split checks shared by the editor, training workers and held-out evaluation."""
import hashlib
import json
import re
import unicodedata
from pathlib import Path

ROLES = ("train", "tune", "test")
NAMES = {"train": "훈련", "tune": "검증", "test": "최종 평가"}
PUBLIC = {
    "269c506af46d22d3b07188c3054b29cedbfc66af4437dd4b9b98803f9d3bc89c": "paper",
    "70357ab2409928dee973addc546c91f7a0498a9e2327f25f405532950a447e82": "add900",
    "93fb0418c5c0b88cd56867497fb7b226c5f4bb247b48bc98cef24f438f236ea1": "label192",
}
INDEX = Path(__file__).with_name("grain_public_splits.json")


def normalize(value):
    return unicodedata.normalize("NFKC", str(value or "")).strip().lower()


def tokens(row):
    # reference_doi identifies the annotation protocol. It does not identify the image.
    for kind, key in (("die", "die"), ("original", "original"), ("original", "original_hash"),
                      ("original", "source_sha256"), ("field", "field"), ("doi", "doi"),
                      ("pixels", "pixel_sha256"), ("image", "image_pixels_sha256")):
        value = normalize(row.get(key))
        if kind == "doi":
            value = re.sub(r"^(?:https?://(?:dx\.)?doi\.org/|doi:\s*)", "", value)
        if value:
            yield kind + ":" + hashlib.sha256(value.encode()).hexdigest()


def merge(*histories):
    """Reject cross-role matches. Reusing the same role is permitted for continued training."""
    seen = {}
    for history in histories:
        if not isinstance(history, dict) or set(history) - set(ROLES):
            raise ValueError("데이터 분할 계보 형식을 확인하세요.")
        for role, keys in history.items():
            if not isinstance(keys, (list, set)):
                raise ValueError("분할별 식별자 목록이 필요합니다.")
            for key in keys:
                if not isinstance(key, str) or not re.fullmatch(r"(die|original|field|doi|pixels|image):[a-f0-9]{64}", key):
                    raise ValueError("분할 계보의 해시가 올바르지 않습니다.")
                other = seen.setdefault(key, role)
                if other != role:
                    raise ValueError(f"데이터 누수 위험 · {NAMES[other]} 및 {NAMES[role]} 사이에 "
                                     f"동일한 {key.split(':')[0]} 자료가 있습니다. 원본별로 한 용도만 지정하세요.")
    return {r: sorted(k for k, v in seen.items() if v == r) for r in ROLES}


def lineage(rows):
    groups = {r: set() for r in ROLES}
    for row in rows:
        if row.get("split") not in groups:
            raise ValueError("훈련·검증·최종 평가 중 하나를 선택하세요.")
        groups[row["split"]].update(tokens(row))
    return merge(groups)


def history(digest, stored=None, parent=None):
    known = PUBLIC.get(digest) or PUBLIC.get(parent)
    public = json.loads(INDEX.read_text(encoding="utf8"))[known] if known else {}
    return merge(public, {} if stored is None else stored)


def check_held_out(model, rows):
    split_history = getattr(model, "split_lineage", {})
    if any(split_history.values()):
        merge(split_history, lineage(rows))
    identities = getattr(model, "development_identity_sha256", None)
    if identities is None:
        return any(split_history.values())
    for field, key in (("die", "dies"), ("original", "originals")):
        seen = set(identities[key])
        if any(hashlib.sha256(value.encode()).hexdigest() in seen for row in rows
               for value in {row.get(field, ""), normalize(row.get(field))}):
            raise ValueError("최종 평가용 Die 또는 원본을 이 가중치의 훈련·검증에 이미 사용했습니다.")
    return True


def check_sample(row, meta):
    role, source = row.get("split"), meta.get("source")
    if (role not in ROLES or source not in ("real", "synthetic") or not normalize(row.get("die"))
            or not row.get("group") or not isinstance(row.get("die"), str)
            or not normalize(row.get("original")) or row["original"] != meta.get("original_sha256")):
        raise ValueError("샘플의 Die, 원본 식별자, 출처와 용도를 확인하세요.")
    synthetic = source == "synthetic" and meta.get("label_origin") == "synthetic_truth"
    if meta.get("reviewed") is not True and not synthetic:
        raise ValueError("검수하지 않은 샘플은 사용할 수 없습니다.")
    if role == "test" and (not (meta.get("label_origin") == "human_manual" or synthetic)
                           or meta.get("agent_assisted") or meta.get("cnn_preview_seen") or meta.get("cnn_applied")):
        raise ValueError("최종 평가에는 모델·에이전트 초안을 보지 않은 수동 라벨이 필요합니다.")
    rect = meta.get("crop_xywh")
    if rect is not None and (not isinstance(rect, list) or len(rect) != 4 or
                             not all(type(x) is int and x >= 0 for x in rect) or min(rect[2:]) <= 0):
        raise ValueError("샘플의 원본 좌표를 확인하세요.")
    if rect is not None and "image_size" in meta:
        w, h = meta["image_size"]
        if rect[0]+rect[2] > w or rect[1]+rect[3] > h:
            raise ValueError("샘플의 범위가 원본 크기를 벗어났습니다.")


class SampleRegistry:
    def __init__(self):
        self.source = None
        self.ids = set()
        self.identities = {}
        self.crops = set()
        self.conditions = {}

    def add(self, row, meta):
        check_sample(row, meta)
        source = meta["source"]
        if self.source is not None and source != self.source:
            raise ValueError("연습 자료와 실측 원본은 별도 데이터셋으로 관리하세요.")
        self.source = source
        sid, role = normalize(row["id"]), row["split"]
        if not sid or sid in self.ids:
            raise ValueError("중복되거나 빈 샘플 ID입니다.")
        self.ids.add(sid)
        die = normalize(row["die"])
        if self.conditions.setdefault(die, row.get("condition")) != row.get("condition"):
            raise ValueError("같은 Die의 공정 조건을 일치시키세요.")
        for key in tokens({**meta, **row}):
            other = self.identities.setdefault(key, role)
            if other != role:
                raise ValueError(f"같은 원본 또는 Die가 {NAMES[other]} 및 {NAMES[role]}에 중복됩니다.")
        crop = (normalize(row["original"]), tuple(meta.get("crop_xywh") or ()))
        if crop in self.crops:
            raise ValueError("같은 원본의 동일 범위가 두 번 포함되었습니다.")
        self.crops.add(crop)


def add900_rows(data):
    """Map release patches to their actual parent field, not a patch filename."""
    parents = {p["folder"].split("/")[-1]: p for p in data["parents"]}
    seen, slots = set(), set()
    if len(parents) != len(data["parents"]):
        raise ValueError("기존 학습자료에 중복된 원본 시야가 있습니다.")
    for row in data["samples"]:
        slot = row["shard"], row["offset"]
        if row["id"] in seen or slot in slots:
            raise ValueError("기존 학습자료의 패치 ID 또는 배열 위치가 중복됩니다.")
        slots.add(slot)
        seen.add(row["id"])
        item = dict(row, field=row["parent"])
        if not row.get("parent") or row["group"] not in ("published", "synthetic"):
            raise ValueError("기존 학습자료의 출처와 원본 시야를 확인하세요.")
        if row["group"] == "published":
            parent = parents.get(row["parent"])
            if not parent or parent["split"] != row["split"] or parent["doi"] != row["doi"]:
                raise ValueError("기존 학습자료의 논문·시야 분할이 일치하지 않습니다.")
            item["source_sha256"] = parent["source_sha256"]
        yield item


def label_role(name):
    kinds = [r for r in ROLES if re.search(rf"(^|_){r}(?:\d+)?(_|$)", name)]
    if len(kinds) != 1:
        raise ValueError(f"분할 이름에 train, tune, test 용도를 명시하세요. ({name})")
    return kinds[0]


def check_label_splits(root, requested, parent=None):
    """splits.json is authoritative. Older expanded tiles have stale meta.split fields."""
    splits = json.loads((root / "splits.json").read_text(encoding="utf8"))
    selected, all_rows, ids = [], [], set()
    for role, spec in requested:
        for name in spec.split("+"):
            if name not in splits or label_role(name) != role or name in selected:
                raise ValueError(f"잘못된 {NAMES[role]} 분할 또는 중복 지정입니다. ({name})")
            selected.append(name)
    for name, tiles in splits.items():
        if name.startswith("pool_"):
            continue
        role = label_role(name)
        for tid in tiles:
            if tid in ids:
                raise ValueError("같은 타일이 두 번 배정되었습니다.")
            ids.add(tid)
            folder = root / "tiles" / tid
            review = folder / "review" / "review.json"
            if not review.is_file() or not (folder / "review" / "boundary.png").is_file():
                continue
            if json.loads(review.read_text(encoding="utf8"))["verdict"] == "reject":
                continue
            meta = json.loads((folder / "meta.json").read_text(encoding="utf8"))
            if not meta.get("source_sha256") or not meta.get("field"):
                raise ValueError(f"{tid} 원본 해시·시야 식별자가 필요합니다.")
            all_rows.append(dict(meta, split=role, split_name=name))
    # Keep original release test data held out even if a local split file was edited.
    merge(json.loads(INDEX.read_text(encoding="utf8"))["label192"], lineage(all_rows))
    if any(not any(row["split_name"] == k for row in all_rows) for k in selected):
        raise ValueError("선택한 분할에 검수 완료 타일이 없습니다.")
    return merge(parent or {}, lineage(row for row in all_rows if row["split_name"] in selected))
