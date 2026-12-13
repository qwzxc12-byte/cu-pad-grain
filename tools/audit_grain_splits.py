"""Compare the two original release archives offline. No pixels are extracted or rewritten."""
import argparse
from collections import Counter
import hashlib
import json
from pathlib import Path
import zipfile

from grain_splits import INDEX, ROLES, add900_rows, label_role, lineage

ADD900 = "8e923c1cea93e44059c3cf1161f65eed6b165e088916616b0293441519db5414"
LABEL192 = "c979e290f85a61e706e8b50236fc1933784bda0759281ffb439de1dcecccd0b6"


def release_index(add, label):
    with zipfile.ZipFile(add) as z:
        data = json.loads(z.read("dataset/manifest.json"))
        for parent in data["parents"]:
            if hashlib.sha256(z.read(parent["source_path"])).hexdigest() != parent["source_sha256"]:
                raise ValueError("논문 원본과 등록된 해시가 다릅니다.")
        rows = list(add900_rows(data))
        old = lineage(rows)
        prior = json.loads(z.read("prior-sources.json"))
        previous = json.loads(z.read("previous-paper-summary.json"))
        if previous["prior_manifest_sha256"] != "96c24c34911480d773b1bc0204a3bcfe8f27a52b6fc7129bb78c89074ba268fb":
            raise ValueError("이전 논문 모델의 분할 기준이 일치하지 않습니다.")
        paper = lineage(row for row in rows if row.get("doi") in prior or row["shard"] == "prior-astra.npz")
    with zipfile.ZipFile(label) as z:
        records = []
        files = set(z.namelist())
        for name, tiles in json.loads(z.read("label192/splits.json")).items():
            if name.startswith("pool_"):
                continue
            for tile in tiles:
                path = f"label192/tiles/{tile}/"
                review = path + "review/review.json"
                if review not in files or json.loads(z.read(review))["verdict"] == "reject":
                    continue
                meta = json.loads(z.read(path + "meta.json"))
                records.append(dict(meta, split=label_role(name)))
    return {"paper": paper, "add900": old, "label192": lineage(records)}


def conflicts(index):
    for left in ROLES:
        for right in ROLES:
            if left != right:
                overlap = set(index["add900"][left]) & set(index["label192"][right])
                if overlap:
                    yield {"add900": left, "label192": right,
                           "overlap": dict(Counter(k.split(":")[0] for k in sorted(overlap)))}


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("add900", type=Path)
    parser.add_argument("label192", type=Path)
    parser.add_argument("--write-index", action="store_true", help="create a new reference index from verified releases")
    args = parser.parse_args()
    index = release_index(args.add900, args.label192)
    if args.write_index:
        for path, digest in [(args.add900, ADD900), (args.label192, LABEL192)]:
            with path.open("rb") as stream:
                if hashlib.file_digest(stream, "sha256").hexdigest() != digest:
                    raise ValueError("공식 원본 ZIP만 기준 목록으로 등록할 수 있습니다.")
        with INDEX.open("x", encoding="utf8") as stream:
            json.dump(index, stream, sort_keys=True, indent=2)
            stream.write("\n")
    problems = list(conflicts(index))
    print(json.dumps({"compatible": not problems, "conflicts": problems}, ensure_ascii=False, indent=2))
    if problems:
        raise SystemExit(2)


if __name__ == "__main__":
    main()
