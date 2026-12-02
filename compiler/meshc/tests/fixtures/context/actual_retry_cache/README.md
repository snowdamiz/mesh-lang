# Bind M17 real source fixture

`sdk_retry_cache.mpl` and `cache.law` are byte-for-byte from Bind
`af65e0ea42442e08b91e3100417c9111e7e283e4`, respectively
`lib/gatewaybatch/sdk_retry_cache.mpl` and
`lib/gatewaybatch/laws-pending/cache.law`.

Test the unchanged lookup law with just its own target import, separately
from the other laws referring to helpers outside the standalone law scope.
The entire original file must not be classified as an unsupported model
if it has a malformed expected expression.
