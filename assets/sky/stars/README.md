# Stars (REMASTER Dynamic sky, #630 phase 3)

`stars.bin`: 9096 stars of the Yale Bright Star Catalogue, 5th revised edition (Hoffleit D., Warren Jr W.H., 1991,
Astronomical Data Center, NSSDC/ADC; CDS VizieR catalogue V/50), baked by `re-notes/tools/star_catalog.py`:

    python3 -I re-notes/tools/star_catalog.py assets/sky/stars/catalog.gz assets/sky/stars/stars.bin

Layout (little-endian): `MHSTARS1`, u32 count, then per star f32 RA and f32 Dec (J2000, radians), i16 V magnitude x 100,
i16 B-V colour x 1000 (0.6 where the catalogue has none). `crates/motorview/src/stars.rs` turns it into the shader's cube grid.

Source: `catalog.gz` (`bsc5.dat`) from the Harvard TDC mirror (http://tdc-www.harvard.edu/catalogs/bsc5.html), the same file
as CDS VizieR V/50 (https://cdsarc.cds.unistra.fr/viz-bin/cat/V/50). Star positions, magnitudes and colours are
astronomical measurements, distributed freely by NASA's Astronomical Data Center and CDS; credit: "Yale Bright Star
Catalogue, 5th ed. (Hoffleit & Warren 1991), via CDS VizieR V/50". Check CDS's conditions of use again before publishing.

The source `catalog.gz` and `ReadMe` are never committed (`.gitignore`).
