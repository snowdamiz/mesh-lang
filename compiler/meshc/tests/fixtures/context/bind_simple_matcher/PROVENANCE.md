# Authentic Bind simple-matcher context fixture

Byte-for-byte Git blobs from Bind commit `cf7b6797d625f6f1f06f4518b510bae47c23970c`, under `evals/gates/loader/simple/`. The manifest still selects only `laws`. The Rust contextual admission test binds the unchanged pending file explicitly; the checked project and source layout are not reduced or rewritten.

| Relative path | Git blob | SHA-256 |
| --- | --- | --- |
| `laws-pending/README.md` | `2525f1dc3fd99fd42450f237fbd8911e4dd8f2c8` | `df8e4d59a24e1f83063f4937b1abf95798837a2dac9e8d7e823124f023a44d2c` |
| `laws-pending/selection.law` | `5f9a4f2e7384661596511ffc048f31117e2a8a52` | `d93a404212df271bce89e7da9be6dd95f6dd9dd541973e83ca1dbc159c3a11e2` |
| `laws/selection.law` | `2015a27adbfa865a01d4d7e900fd170232e3d393` | `4cd1519c39491cc876f5a2ee24f6e11103c6f0be0a48a3f31138141b74b006bd` |
| `main.mpl` | `28f42c64c0af6c082d8e4dd1e12558cf6c656b59` | `017eee7033de08d4c7f66dc82b493593ca852b0fb28b7ebe83e83165b5e3ae21` |
| `matcher.mpl` | `17e516b603b563b2d177389c44a1981e8068c887` | `c1192db3a047dc43bb488c4ff01cbe3b450165f9367863b5253e27f8cfb8dda6` |
| `mesh.toml` | `bb1f8eef2ba815f37f98625b37d18b46e5f3ff82` | `b27ed608db51b6f9d4ee8fa420fdc408c7a70d7c6efc92f03dc1b15389c055e9` |
| `tests/matcher.test.mpl` | `7b0ad8c3f6a6b639c5ef22d2df0c60d233a702c2` | `3037d3e7ed9096e838da1414359d753f886228c89c279aec99b8b553268c586b` |

The original verifier candidate is Mesh `749fab8e1137305258015af2b7b7a27632bf06e3`. Reported hosted artifact 15603591378 (SHA-256 `91620e87d431216059cad1ce4928fcfe70b2da2a75a97060694d34906c2129de`) reported V0101 for the context import Value conflicting with Text. The archived run was not downloaded or rerun for this source-only change.
