# Bind M17 real source fixture

All four implementation modules and four pending law files are byte-for-byte
from Bind `85e9f7b3d7616082bcc22aa9bc87722725cc65f7`,
`lib/objectstore` and its `laws-pending` directory, respectively. These
tests type-check and lower but never execute networking or store operations.

The original `object_path.law` is intentionally missing
`context from SigV4 import SigningScope`. Test the unchanged law as a
binding failure, then add that explicit selection without changing the body
or target signature. The other three laws are tested unchanged.
