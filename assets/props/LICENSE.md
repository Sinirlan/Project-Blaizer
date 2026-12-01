# Props (Remaster world fill, re-notes/12-world-fill.md 12.17)

Embedded in the binaries with `include_bytes!` (crates/motorview/src/procgen/streetlamp.rs, crates/motorview/src/prop_models.rs).

| File | Source | Author | Licence |
|---|---|---|---|
| street-lamp.glb | made by `tools/blender/props/street_lamp_slim.py` (#686) from reference_materials/models/Street+Lamp.glb: the mesh, its base colour and emissive maps at 512²; the normal and metallic-roughness maps dropped | the project's author (own model) | the project's licence, AGPL-3.0-or-later |
| trains/hs_front.glb | made by `tools/props/hs_train_prep.py` (#756) from Sketchfab "HighSpeed_Front" (https://sketchfab.com/3d-models/highspeed-front-118504746a324df7ae7ea118af631ce7). Changes: scaled x2, node transforms and wheels baked, one primitive per material, clear coat folded into roughness, alpha dropped, re-wound | dannzjs (https://sketchfab.com/dannzjs) | CC-BY-4.0 (http://creativecommons.org/licenses/by/4.0/) |
| vtol/vtol.glb | made by `tools/props/vtol_prep.py` (#757, runs in Blender) from Sketchfab "VTO Lconcept Aicraft" (https://sketchfab.com/3d-models/vto-lconcept-aicraft-6787c807f2694b90aff2e2b496122655). Changes: polygons removed (the user's cleaned copy), meshes regrouped into moving parts, scaled x2.4, turned, re-centred, textures and extras dropped. This GLB stays under the same licence (ShareAlike) | Herrsher (https://sketchfab.com/Herrsher) | CC-BY-SA-4.0 (http://creativecommons.org/licenses/by-sa/4.0/) |
| trains/hs_wagon.glb | made by `tools/props/hs_train_prep.py` (#756) from Sketchfab "High Speed_ Wagon" (https://sketchfab.com/3d-models/high-speed--wagon-73f203c89f0c4da0b58f412c7ce52429). Changes: as hs_front.glb, the windows drawn opaque | dannzjs (https://sketchfab.com/dannzjs) | CC-BY-4.0 (http://creativecommons.org/licenses/by/4.0/) |

Credits as the licence asks:

- This work is based on "HighSpeed_Front" (https://sketchfab.com/3d-models/highspeed-front-118504746a324df7ae7ea118af631ce7) by dannzjs (https://sketchfab.com/dannzjs) licensed under CC-BY-4.0 (http://creativecommons.org/licenses/by/4.0/)
- This work is based on "High Speed_ Wagon" (https://sketchfab.com/3d-models/high-speed--wagon-73f203c89f0c4da0b58f412c7ce52429) by dannzjs (https://sketchfab.com/dannzjs) licensed under CC-BY-4.0 (http://creativecommons.org/licenses/by/4.0/)
- This work is based on "VTO Lconcept Aicraft" (https://sketchfab.com/3d-models/vto-lconcept-aicraft-6787c807f2694b90aff2e2b496122655) by Herrsher (https://sketchfab.com/Herrsher) licensed under CC-BY-SA-4.0 (http://creativecommons.org/licenses/by-sa/4.0/). The modified model `vtol/vtol.glb` is licensed under CC-BY-SA-4.0 too.
