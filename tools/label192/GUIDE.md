# 192 px Cu grain-boundary labeling: annotator guide

Read this whole file before your first tile. COMPANY.md explains how the lead agent prepares the workspace.

## Purpose
Each tile is a 192 x 192 px crop (thin images: 192 x height, at least 96 px) of a FIB ion-channeling-contrast or SEM channeling-contrast micrograph of copper. Company tiles (splits company_train, company_tune, company_test) come from company Cu pad cross-sections. Public tiles (splits train, train_add, tune, test, test_add) come from open-access papers and are finished examples. In channeling contrast every grain and every twin lamella shows its own fairly uniform gray level. Your labels are the complete ground truth for training and testing the DS U-Net boundary detector of cu-pad-grain, so every visible boundary inside the tile must be traced.

## What to trace
- A boundary is any line where two adjacent Cu regions with different channeling contrast meet. This includes grain boundaries and twin boundaries. A thin twin lamella has two boundaries, one on each side. Twin boundaries count as grain boundaries.
- Trace boundaries that touch the tile edge. Use the context margin outside the orange square to see where they go and extend the polyline 1 to 2 px past the edge (coordinates from -2 to 193 are allowed).
- Continue every polyline until it meets another boundary (a junction), the tile edge, or non-Cu. Put the end vertex exactly on the other line, using the same coordinates as that line's vertex or a point on it. The snapping step keeps end vertices fixed so junctions stay joined.
- S = clear boundary. W = faint but certain boundary (the two gray levels are close and the step is easy to miss in the raw view).

## What not to trace
Polishing scratches, FIB curtaining streaks, noise or JPEG block texture, smooth shading inside one grain, and the outlines of figure annotations or data-bar text. Edges of voids or pores are not boundaries. Mark the void itself as X. Do not draw two lines 1 to 3 px apart along one step: one step gets one line.

## Areas
- X = non-Cu: voids, pores, other layers (Si, Ti, oxide, solder, IMC, passivation, protective Pt), bond-line gaps, scale bars, text, arrows, panel borders, white margins, the instrument data bar. Make X polygons 1 to 2 px wider than the printed mark so its blurred halo is not left as Cu. cu-hint.png is the region of interest the lead agent supplied. Use it only as a hint.
- U = uncertain: small polygons only where you cannot tell whether a boundary exists or where it runs (strong blur, overlapping marks, curtaining over a possible boundary). Do not use U to skip work. Typical tiles have under 10% U, and over 30% blocks training.
- Everything inside Cu that is neither U nor on a traced line is scored as grain interior. A missed boundary therefore becomes a wrong negative.

## Accuracy
- Place the centerline within 1 px of the visible step. Put vertices every 8 to 15 px along curves and at every corner.
- S and W lines are snapped up to 2 px onto the strongest nearby step. For parallel boundaries closer than about 5 px (thin twins) write S/1 or S/0 so a line does not jump to its neighbour.
- Use the 8x zoom boxes to read coordinates. Grid lines are every 8 px at 8x and every 16 px at 4x, and the numbers are tile coordinates.

## Commands
Set these once per PowerShell session. The lead agent gives you the three paths.

    $env:CU_LABEL192_WORKSPACE = "D:\CuLabel\label192"
    $py = "C:\CuTools\python-env\Scripts\python.exe"
    $tool = "C:\CuTools\Cu-grain-training-0.4.26\tools\label192"

    & $py -X utf8 "$tool\company192.py" claim astra YOUR-AGENT-NAME
    & $py -X utf8 "$tool\label192.py" view TILE [--role astra] [--box X Y W H] [--zoom 8]
    & $py -X utf8 "$tool\label192.py" render TILE --role astra

Paths below are relative to the workspace folder.

## Workflow for each tile
1. Claim a tile with `claim astra YOUR-AGENT-NAME`. It prints a tile id, or NONE when no tile is left. Stop at NONE.
2. `view TILE` and open tiles\TILE\views\full-raw.png and tiles\TILE\views\full-enhanced.png.
3. Zoom into quadrants: `view TILE --box 0 0 96 96 --zoom 8`, then 96 0 96 96, 0 96 96 96 and 96 96 96 96. Thin tiles use their own height.
4. Write tiles\TILE\astra\design.txt (create the astra folder). Syntax:

       S x,y x,y ...   strong boundary polyline
       W x,y x,y ...   weak boundary polyline
       S/0, S/1, W/1   snap radius override
       U x,y x,y x,y   uncertain polygon
       X x,y x,y x,y   non-Cu polygon
       # comment

5. `render TILE --role astra`, then check tiles\TILE\views\full-astra-overlay.png and zoomed overlays (`view TILE --role astra --box X Y W H --zoom 8`). Fix and re-render until every visible boundary is traced and every reported open end is resolved. An open end that is a real termination (for example a twin tip inside a grain) gets a comment such as `# open end 57,83: twin tip`.
6. Write tiles\TILE\astra\done.json as `{"tile": "...", "minutes": N, "difficulty": "easy|medium|hard", "notes": "..."}`.
7. Claim the next tile.

## Finished examples
Before your first company tile, open the review overlays of these public tiles (`view TILE --role review` and tiles\TILE\review\design.txt):

| Tile | Shows |
|---|---|
| train-A-juang2018-f5c-x0080-y0860 | twin lamellae, both sides of each lamella |
| add-A-lu24-4b-x1536-y0192 | columnar grains with twins |
| new-ma19010036-f5a-x0102-y0154 | fine equiaxed grains, over 200 regions |
| new-nano13040709-f3a-x0061-y0300 | printed panel label covered by X |
| new-ma15144944-f3a-x0311-y0147 | text and other layers as X |
| add-B-huang-F7d-x1018-y0428 | faint W boundaries |

## Rules
- Write only in tiles\<your tile>\astra\ and tiles\<your tile>\views\. company192.py writes the claim file.
- Never open the review folder of a company tile. Public example review folders are allowed.
- Do not use neural-network output, the project's DS U-Net, or edge detectors to place lines. Label from the images.
- Do not change the tools or other tiles. Do not run git, delete files, or copy images out of the workspace. Company images and labels stay inside the company-approved environment.
