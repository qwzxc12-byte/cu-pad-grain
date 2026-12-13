"""Build the Windows training bundle from release files and approved public weights."""
import argparse
from pathlib import Path
from tempfile import NamedTemporaryFile
import zipfile


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("version")
    args = parser.parse_args()
    version = args.version
    if len(version.split(".")) != 3 or not all(i.isdecimal() for i in version.split(".")):
        parser.error("Expected a three-component release version")
    root = Path(__file__).resolve().parents[1]
    dist = root / "dist"
    target = dist / f"Cu-grain-training-{version}.zip"
    if target.exists():
        parser.error(f"Already exists: {target}")
    files = [(dist, path) for path in (
        f"cu-pad-grain-{version}.exe", f"cu-grain-preprocess-{version}.exe", f"Cu-grain-training-{version}.cmd",
        "cu-ds-model/DS.pt", "cu-ds-model/best-head.pt", "cu-ds-model/SOURCES.txt",
        *(f"cu-ds-model/checkpoints/{name}.pt" for name in
          ("paper-unet", "add900-e17", "label192-real109", "r3-ds384", "r3-convnext384")))]
    docs = root / "docs"
    files.extend((docs, name) for name in ("경계-학습-안내.md", "회사-LLM-학습데이터-지침.md", "R3-회사학습.md"))
    files.append((docs, "AI-환경진단.md"))
    files.append((docs, "데이터-분할과-ECD.md"))
    files.append((docs, "최종-평가.md"))
    if version in ("0.4.32", "0.4.33"):
        files.append((docs, "공개-구리-자료.md"))
        files.append((dist, "Cu-grain-public-boundaries-0.4.32.zip"))
        files.extend((root, "tools/"+name+".py") for name in (
            "benchmark_small_grains", "audit_grain_benchmark", "audit_grain_contacts", "audit_label_quality",
            "audit_public_boundaries", "audit_epoch_weights", "train_public_reference",
            "prepare_public_cu", "cu_register", "audit_public_masks"))
    files.extend((root, "tools/" + name) for name in (
        "requirements-cu128.txt", "setup_cu_python.ps1", "grain_diagnostics.py",
        "grain_splits.py", "audit_grain_splits.py", "grain_public_splits.json", "grain_dataset_zip.py"))
    files.extend((docs, path.relative_to(docs)) for path in sorted((docs/"images/guide/training").glob("*.png")))
    files.extend((root, "tools/"+name+".py") for name in (
        "grain_annotation", "grain_links", "grain_cu", "grain_nn", "grain_zpr19", "grain_s4_candidates", "grain_finetune_s4", "company_compare", "grain_assessment", "grain_assessment_report"))
    if version == "0.4.33":
        files.extend((dist, "cu-0.4.33/cu-grain-0.4.33-final."+ext) for ext in ("pt","json"))
        files.append((root, "models/cu-0.4.33/final.sha256"))
        files.append((dist, "Cu-grain-real-boundaries-0.4.33.zip"))
        files.extend((root, "tools/"+name+".py") for name in (
            "cu_microscopy", "train_cu_links", "train_cu_decoder", "select_cu_decoder",
            "grain_contours", "cu_affinity", "train_cu_contours", "train_cu_route",
            "train_cu_interfaces", "audit_cu_probes", "freeze_cu_model", "train_cu_cost",
            "evaluate_cu33", "report_cu33", "render_cu33"))
        files.append((root, "tools/cu_compare_page.html"))
        files.extend((root, "research/cu-0.4.33/"+name) for name in (
            "annotations.json", "sources.json", "protocol.md", "selection.md", "contacts.json",
            "README.md", "freeze.json"))
        files.append((docs, "0.4.33-검증-결과.md"))
    for pattern in ("*.md", "*.py"):
        files.extend((root, path.relative_to(root)) for path in sorted((root/"tools/label192").glob(pattern)))
    files.extend((root, "tools/r3_pair/"+name) for name in
                 ("__init__.py", "detect.py", "graph.py", "model.py", "regions.py", "pair-lr-ds-fold0.json"))
    with NamedTemporaryFile(dir=dist, suffix=".partial", delete=False) as handle:
        temporary = Path(handle.name)
    try:
        with zipfile.ZipFile(temporary, "w", zipfile.ZIP_DEFLATED, compresslevel=3) as archive:
            for base, name in files:
                archive.write(base / name, name)
        temporary.rename(target)
    finally:
        temporary.unlink(missing_ok=True)
    print(target)


if __name__ == "__main__":
    main()
