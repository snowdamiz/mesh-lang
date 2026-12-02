from ParserRuntime.Cursor import ScanInput, byte, slice

pub struct Token do
  start :: Int
  stop :: Int
end

pub struct TextBody do
  source :: ScanInput
  tokens :: List<Token>
  count :: Int
end

fn separator_width(source :: ScanInput, at :: Int) -> Int do
  let first = byte(source, at)
  if (first >= 9 && first <= 13) || first == 32 || first == 44 || first == 61 do
    return 1
  end
  if first < 194 do
    return 0
  end
  # Remaining Unicode White_Space code points, in UTF-8.
  let second = byte(source, at + 1)
  let third = byte(source, at + 2)
  case first do
    194 when second == 133 || second == 160 -> 2
    225 when second == 154 && third == 128 -> 3
    226 when second == 128
      && ((third >= 128 && third <= 138) || third == 168 || third == 169 || third == 175) -> 3
    226 when second == 129 && third == 159 -> 3
    227 when second == 128 && third == 128 -> 3
    _ -> 0
  end
end

pub fn char_start(source :: ScanInput, at :: Int) -> Bool do
  let c = byte(source, at)
  c < 128 || c >= 192
end

# The cursor enters at a UTF-8 scalar boundary (zero or just after a
# complete separator). Skip only adjacent separators, never token bytes.
fn skip_separators(source :: ScanInput, at :: Int) -> Int do
  if at == source.size do
    return at
  end
  let width = separator_width(source, at)
  if width == 0 do
    at
  else
    skip_separators(source, at + width)
  end
end

# Inside a nonempty token, continuation bytes are ordinary nonseparators.
# Return both the exclusive token end and the cursor after its delimiter.
fn scan_end(source :: ScanInput, at :: Int) -> (Int, Int) do
  if at == source.size do
    return (at, at)
  end
  let width = separator_width(source, at)
  if width > 0 do
    (at, at + width)
  else
    scan_end(source, at + 1)
  end
end

fn next_token(source :: ScanInput, at :: Int) -> Option<(Token, Int)> do
  let start = skip_separators(source, at)
  if start == source.size do
    return None
  end
  let (stop, resume) = scan_end(source, start + 1)
  Some((Token { start: start, stop: stop }, resume))
end

# Append only to a small fixed-size block, never the growing result.
fn collect_block(source :: ScanInput,
  at :: Int,
  remaining :: Int,
  tokens :: List<Token>) -> (List<Token>, Int) do
  if remaining == 0 || at == source.size do
    return (tokens, at)
  end
  case next_token(source, at) do
    None -> (tokens, source.size)
    Some((token, resume)) -> collect_block(source,
      resume,
      remaining - 1,
      List.append(tokens, token))
  end
end

# Each token consumes at least one source byte, so size is a sufficient
# initial budget. Split that budget before materializing lists; each
# token participates in at most one bounded leaf and one join per level.
# EOF short-circuits unused subtrees, including a separator-only suffix.
fn collect_tokens(source :: ScanInput, at :: Int, budget :: Int) -> (List<Token>, Int) do
  if budget == 0 || at == source.size do
    return ([], at)
  end
  if budget <= 32 do
    return collect_block(source, at, budget, [])
  end
  let half = budget / 2
  let (left, resume) = collect_tokens(source, at, half)
  if resume == source.size do
    return (left, resume)
  end
  let (right, stop) = collect_tokens(source, resume, budget - half)
  if List.length(right) == 0 do
    (left, stop)
  else
    (left ++ right, stop)
  end
end

pub fn slice_text(source :: ScanInput, start :: Int, stop :: Int) -> String do
  case slice(source, start, stop) do
    Ok(text) -> text
    Err(reason) -> panic(reason)
  end
end

pub fn tokenize(body :: String) -> TextBody!String do
  let raw = Bytes.from_utf8(body)
  let size = Bytes.length(raw)
  if size > 65536 do
    return Err("matcher body exceeds 65536 bytes")
  end
  let source = ScanInput { raw: raw, bytes: Bytes.to_list(raw), size: size }
  let (tokens, _) = collect_tokens(source, 0, size)
  Ok(TextBody { source: source, tokens: tokens, count: List.length(tokens) })
end

pub fn token_at(body :: TextBody, at :: Int, low :: Int, high :: Int) -> Int do
  if low >= high do
    return low
  end
  let mid = low + (high - low) / 2
  if List.get(body.tokens, mid).stop <= at do
    token_at(body, at, mid + 1, high)
  else
    token_at(body, at, low, mid)
  end
end
