pub struct ScanInput do
  raw :: Bytes
  bytes :: List<Int>
  size :: Int
end

pub fn scan_input(text :: String) -> ScanInput do
  let raw = Bytes.from_utf8(text)
  ScanInput { raw: raw, bytes: Bytes.to_list(raw), size: Bytes.length(raw) }
end

pub fn byte(src :: ScanInput, at :: Int) -> Int do
  if at < 0 || at >= src.size do
    -1
  else
    List.get(src.bytes, at)
  end
end

pub fn slice(src :: ScanInput, start :: Int, stop :: Int) -> String!String do
  let part = Bytes.slice(src.raw, start, stop - start)?
  Bytes.to_utf8(part)
end

pub fn digit(c :: Int) -> Bool do
  c >= 48 && c <= 57
end

pub fn lower_alpha(c :: Int) -> Bool do
  c >= 97 && c <= 122
end

pub fn hex_digit(c :: Int) -> Bool do
  digit(c) || (c >= 65 && c <= 70) || (c >= 97 && c <= 102)
end

pub fn ascii_space(c :: Int) -> Bool do
  c == 32 || c == 9 || c == 10 || c == 13
end

pub fn scan_while(src :: ScanInput, at :: Int, limit :: Int, accepts) -> Int do
  if at >= limit || !accepts(List.get(src.bytes, at)) do
    at
  else
    scan_while(src, at + 1, limit, accepts)
  end
end

pub fn literal_at(src :: ScanInput, at :: Int, lit :: ScanInput) -> Bool do
  if lit.size > src.size - at do
    return false
  end
  literal_bytes_match(src, at, lit, 0)
end

fn literal_bytes_match(src :: ScanInput, at :: Int, lit :: ScanInput, offset :: Int) -> Bool do
  if offset == lit.size do
    true
  else if byte(src, at + offset) != byte(lit, offset) do
    false
  else
    literal_bytes_match(src, at, lit, offset + 1)
  end
end

fn utf8_boundary(src :: ScanInput, stop :: Int) -> Int do
  let c = byte(src, stop)
  if c >= 128 && c < 192 do
    utf8_boundary(src, stop + 1)
  else
    stop
  end
end

# Grow the search window only as far as needed. The string primitives search
# for a literal, and the sum of the window sizes is linear in bytes consumed.
pub fn find_literal(src :: ScanInput,
  at :: Int,
  lit :: String,
  width :: Int,
  limit :: Int) -> Int!String do
  let stop = utf8_boundary(src, min_int(at + width, limit))
  let window = slice(src, at, stop)?
  if String.contains(window, lit) do
    let prefix = List.head(String.split(window, lit))
    return Ok(at + Bytes.length(Bytes.from_utf8(prefix)))
  end
  if stop >= limit do
    Err("literal missing")
  else
    find_literal(src, at, lit, width * 2, limit)
  end
end

fn sign_end(src :: ScanInput, at :: Int) -> Int do
  let c = byte(src, at)
  if c == 43 || c == 45 do
    at + 1
  else
    at
  end
end

pub fn number_end(src :: ScanInput, at :: Int, limit :: Int, decimal :: Bool) -> Int do
  if at >= limit do
    return at
  end
  let start = sign_end(src, at)
  let digits = scan_while(src, start, limit, digit)
  # A decimal point belongs to the number only with a digit inside its bound.
  let fraction = if decimal && digits + 1 < limit && byte(src, digits) == 46
    && digit(byte(src, digits + 1)) do
    scan_while(src, digits + 2, limit, digit)
  else
    digits
  end
  if digits == start && fraction <= digits + 1 do
    return at
  end
  let e = byte(src, fraction)
  if decimal && fraction < limit && (e == 101 || e == 69) do
    let exp_start = sign_end(src, fraction + 1)
    let exponent = scan_while(src, exp_start, limit, digit)
    if exponent == exp_start do
      fraction
    else
      exponent
    end
  else
    fraction
  end
end

pub fn min_int(a :: Int, b :: Int) -> Int do
  if a < b do
    a
  else
    b
  end
end
