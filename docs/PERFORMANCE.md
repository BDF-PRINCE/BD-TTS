# Performance

Judge speed only with `--release` or `--profile fast`, never a plain debug build.
Debug builds optimise dependencies but leave this crate at `opt-level = 1`, add
debug assertions, and are not a measurement of the shipping program.
