# Cliff rock (Remaster world fill cliffs, #725, re-notes/09-remaster.md "Cliff material")

Embedded in the binaries with `include_bytes!` (crates/motorview/src/scene.rs `fill_material`, `fill_base`).

| File | Source | Authors | Licence |
|---|---|---|---|
| colour.png | cliff_side_diff_2k.jpg (rgb, × crevice darkening from cliff_side_disp_2k.png) + the height (a), box-downscaled to 1024² | Poly Haven "Cliff Side": James Ray Cock and Dario Barresi (photography), Jenelle van Heerden (processing) | CC0 1.0 |
| normal_rough.png | cliff_side_nor_gl_2k.exr (rgb, OpenGL) + cliff_side_rough_2k.exr (a), box-downscaled to 1024² | as above | CC0 1.0 |
| base.png | colour.png's rgb, box-downscaled to 256², a = 255 | as above | CC0 1.0 |

Source: https://polyhaven.com/a/cliff_side (the 2K set, in reference_materials/textures/rock/cliff_side_2k).
Made by `python3 -I re-notes/tools/cliff_tex.py`.
