# Company training data with LLM agents: lead agent playbook

You are the lead agent. The user asked you to build additional DS U-Net training data from company Cu pad micrographs, train a model, and validate it, the same way the public 192 px dataset of cu-pad-grain 0.4.26 was built. Follow these steps in order and report to the user in Korean.

## 0. Ground rules
- Company images, tiles and labels stay inside the company-approved environment. Use only LLM agents and tools that the user confirms are approved for company data. Never upload them, put them in a Git repository, or paste them into external services.
- Do not delete files, edit the public tiles, or change the tools. Keep the original images untouched. The workspace is separate from any Git checkout.
- Ask the user before steps that need a decision: the image list, the Die split, labeling scale, and adopting a trained model.

## 1. What you need
| Item | Where |
|---|---|
| Release folder | unpacked Cu-grain-training-0.4.26.zip: cu-pad-grain-0.4.26.exe, cu-grain-preprocess-0.4.26.exe, cu-ds-model\, tools\ |
| Best public weights | cu-ds-model\checkpoints\label192-real109.pt (also a separate release asset) |
| Public label workspace | unpacked Cu-grain-label192-dataset.zip (folder label192 with splits.json, tiles\, fields\) |
| Python | the training Python with CUDA PyTorch, NumPy, SciPy, scikit-image, OpenCV and Pillow (CU_GRAIN_PYTHON of the analyzer) |
| GPU | one CUDA GPU. 6 GB was enough for training at batch 4 |

PowerShell setup used by every command below:

    $env:CU_LABEL192_WORKSPACE = "D:\CuLabel\label192"          # unpacked dataset folder
    $py = "C:\CuTools\python-env\Scripts\python.exe"
    $rel = "C:\CuTools\Cu-grain-training-0.4.26"
    $tool = "$rel\tools\label192"
    $base = "$rel\cu-ds-model\checkpoints\label192-real109.pt"

Check the setup: `& $py -X utf8 "$tool\company192.py" status` prints three empty company splits, and `& $py -X utf8 "$tool\label192.py" view train-A-juang2018-f5c-x0080-y0860 --role review` writes PNG paths. The runner is found in $rel automatically. Set CU_GRAIN_RUNNER if it is elsewhere.

## 2. Plan the data with the user
Collect, for every image: file path, Die ID, process condition, pixel size (the analyzer shows it from the TIFF metadata), and the analysed area. Exclude the instrument data bar with `--crop` and give a Cu ROI mask with `--roi` when the image contains other layers.

Split by Die. One Die and one original image belong to one split only (company192.py enforces this).

| Split | Use | Suggested size |
|---|---|---|
| company_train | training | at least 60 tiles from at least 6 Dies |
| company_tune | epoch and threshold selection | at least 20 tiles from at least 2 Dies |
| company_test | final score only, never used to choose anything | at least 20 tiles from at least 2 Dies, more Dies is better |

Keep at most 6 tiles per image so that Dies and conditions, rather than one image, dominate. In the public experiment a difference below 0.02 in paper-macro F1 was within the noise of 7 test groups, so more test Dies give a more reliable answer. Show the plan (images, Dies, splits, expected tile counts) to the user and wait for confirmation.

## 3. Add the images

    & $py -X utf8 "$tool\company192.py" add "D:\CuRaw\W3_D07_case1.tif" --die W3-D07 --split company_train --crop 0 0 1536 1024 --px-nm 4.2 4.2 --condition "anneal 300C"

Repeat for every image. Each call creates fields\<key>\ (preprocessed contrast.pgm) and tiles\<key>-tx####-ty####\ with raw.png, context.png, cu-hint.png and meta.json, and appends the tiles to splits.json. Run `status` afterwards and open a few tiles\<tile>\raw.png to confirm the tiles show Cu grains.

## 4. Label and review with agents
- Annotators follow GUIDE.md and write tiles\<tile>\astra\. Reviewers follow REVIEW.md and write tiles\<tile>\review\. Use the strongest available model for annotation and a different strong model for review. In the public dataset the annotator ran at maximum reasoning effort and the reviewer at extra-high effort.
- Start several annotators in parallel, as many as the user allows. Each one claims tiles one at a time, so they never collide. Start reviewers once labeled tiles exist. One tile took 10 to 20 minutes per role.
- Give every agent the three paths ($env:CU_LABEL192_WORKSPACE, $py, $tool), a unique agent name and these prompts.

Annotator prompt:

    You label Cu grain boundaries on 192 px tiles. Read <tool>\GUIDE.md completely and follow it exactly.
    Workspace: <workspace>. Python: <py>. Tools: <tool>. Your agent name: <name>.
    Repeat: claim a tile with company192.py claim astra <name>, label it, render, write done.json.
    Stop when claim prints NONE, then report the tiles you finished with minutes and difficulty.

Reviewer prompt:

    You review and correct Cu grain-boundary labels on 192 px tiles. Read <tool>\GUIDE.md and <tool>\REVIEW.md
    completely and follow them exactly. Workspace: <workspace>. Python: <py>. Tools: <tool>. Your agent name: <name>.
    Repeat: claim a tile with company192.py claim review <name>, review it, render --role review, write review.json.
    Stop when claim prints NONE, then report a table of tile, verdict and error counts, and the annotator errors you saw.

- If an agent stops in the middle of a tile, `company192.py release TILE astra` (or review) returns the tile to the queue.

## 5. Quality gate before training
1. `company192.py status` must exit with code 0 and print `ready_for_training True`. It flags unrendered reviews, open ends without a note, uncertain area over 30% and tiles without boundaries.
2. Show the user tiles\<tile>\views\full-review-overlay.png for at least 10% of the tiles, covering every Die. Fix what the user rejects (send the tile back to a reviewer).
3. Summarize the review statistics: verdicts and the sum of each error count per split.

## 6. Train
Main run: start from the best public weights and fine-tune on public plus company tiles, choosing the epoch on company_tune.

    & $py -X utf8 "$tool\train192.py" C1 --data real --start $base --train-split train+train_add+company_train --tune-split company_tune --epochs 20 --patience 15

- The run writes runs\C1\best.pt, epochs.csv, config.json and summary.json in the workspace. About 4 to 10 seconds per epoch for 100 to 200 tiles on a laptop RTX 4050.
- Optional comparison when company_train has at least 60 reviewed tiles: company tiles only (`--train-split company_train`), or a synthetic stage calibrated on company tiles:

      & $py -X utf8 "$tool\calibrate192.py" --split company_train --out calibration-company.json
      & $py -X utf8 "$tool\synth192.py" train 2000 --calibration calibration-company.json --out synthetic-company
      & $py -X utf8 "$tool\train192.py" C2-S --data synthetic --synthetic-dirs synthetic synthetic-company --tune-split company_tune --epochs 20
      & $py -X utf8 "$tool\train192.py" C2-R --data real --start runs\C2-S\best.pt --train-split train+train_add+company_train --tune-split company_tune --epochs 20 --patience 15

  `train192.py --start ds-head` needs DS.pt and best-head.pt in $rel\cu-ds-model.

## 7. Validate
Score the public baseline and the new model on company_tune and company_test. company_test decides nothing during training, so its score is the result.

    & $py -X utf8 "$tool\eval192.py" "base=$base" "C1=runs\C1\best.pt" --splits company_tune company_test
    & $py -X utf8 "$tool\compare192.py" base C1 --split company_test
    & $py -X utf8 "$tool\sweep192.py" C1 "base=$base" --tune-split company_tune --test-split company_test

- eval192 writes eval\summary.csv and eval\<model>-<split>.json with S4 and S5 (after watershed) boundary F1, precision, recall and weak-boundary recall, scored within 2 px. Macro F1 averages Dies.
- compare192 prints per-Die S5 F1 and a paired bootstrap over Dies of the macro F1 difference with its 95% interval and P(better).
- sweep192 chooses the S4 cutoff on company_tune and reports company_test at that cutoff and at every cutoff.
- Recommend the new model when company_test S5 macro F1 is higher than base, P(better) is at least 0.9, and company_tune also improved. Otherwise recommend keeping label192-real109.pt and say which Dies failed.

If the tune-chosen cutoff differs from 0.65 and you recommend it, write it into the checkpoint so the analyzer uses it at sensitivity 40:

    & $py -c "import torch,sys; p=sys.argv[1]; c=torch.load(p,weights_only=True); c['threshold']=float(sys.argv[2]); torch.save(c,p.replace('.pt','-t'+sys.argv[2]+'.pt'))" runs\C1\best.pt 0.55

## 8. Deliver and report
- The model file is runs\C1\best.pt (or the -t copy). The user opens it in cu-pad-grain with 내 PC에서 .pt 열기 (ROI 확인, 경계 검출 방법, DS U-Net 학습한 가중치 파일), or copies it into $rel\cu-ds-model\checkpoints with a descriptive name.
- Report in Korean: images, Dies and tiles per split, review verdicts and error counts, training settings and best epoch, the result table (company_tune and company_test S5 macro F1, pooled F1, precision, recall, weak-boundary recall for base and the new model), per-Die F1, the bootstrap interval, the cutoff, the recommendation, and limitations (AI labels without expert or EBSD check, number of test Dies).
