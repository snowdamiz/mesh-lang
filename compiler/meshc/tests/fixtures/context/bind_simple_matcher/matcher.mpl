pub type Step do
  Literal(String)
  CaptureInt
  CaptureFloat
  CaptureWord
  CaptureUntil
end

pub type Value do
  Whole(Int)
  Decimal(Float)
  Text(String)
end

pub type Fields do
  NoFields
  Field(Value, Fields)
end

pub struct Winner do
  template_id :: Int
  literal_count :: Int
end

pub struct Match do
  winner :: Winner
  fields :: Fields
end

struct Token do
  text :: String
  start :: Int
  stop :: Int
end

pub struct Trie do
  terminal :: Option<Winner>
  literals :: Map<String, Trie>
  integers :: Option<Trie>
  floats :: Option<Trie>
  words :: Option<Trie>
  untils :: Option<Trie>
end

pub fn empty_trie() -> Trie do
  Trie {
    terminal: None,
    literals: Map.new(),
    integers: None,
    floats: None,
    words: None,
    untils: None
  }
end

# Tie-breaking predicates are independently checked by the scalar laws.
pub fn lower_id_wins(existing :: Int, candidate :: Int) -> Bool do
  existing < candidate
end

pub fn more_literals_win(current :: Int, candidate :: Int) -> Bool do
  candidate > current
end

fn insert_wildcard(child :: Option<Trie>,
  steps :: List<Step>,
  index :: Int,
  winner :: Winner) -> Option<Trie> do
  let node = case child do
    Some(existing) -> existing
    None -> empty_trie()
  end
  Some(insert(node, steps, index, winner))
end

fn insert(node :: Trie, steps :: List<Step>, index :: Int, winner :: Winner) -> Trie do
  if index == List.length(steps) do
    let selected = case node.terminal do
      Some(existing) when lower_id_wins(existing.template_id, winner.template_id) -> existing
      _ -> winner
    end
    return %{node | terminal: Some(selected)}
  end
  let next = index + 1
  case List.get(steps, index) do
    Literal(token) ->
      let child = if Map.has_key(node.literals, token) do
        Map.get(node.literals, token)
      else
        empty_trie()
      end
      %{node | literals: Map.put(node.literals, token, insert(child, steps, next, winner))}
    CaptureInt -> %{node | integers: insert_wildcard(node.integers, steps, next, winner)}
    CaptureFloat -> %{node | floats: insert_wildcard(node.floats, steps, next, winner)}
    CaptureWord -> %{node | words: insert_wildcard(node.words, steps, next, winner)}
    CaptureUntil -> %{node | untils: insert_wildcard(node.untils, steps, next, winner)}
  end
end

pub fn add_template(trie :: Trie, template_id :: Int, steps :: List<Step>) -> Trie do
  let literal_count = List.reduce(steps,
    0,
    fn count, step -> case step do
      Literal(_) -> count + 1
      _ -> count
    end end)
  insert(trie, steps, 0, Winner { template_id: template_id, literal_count: literal_count })
end

fn collect_tokens(parts :: List<String>,
  index :: Int,
  offset :: Int,
  tokens :: List<Token>) -> List<Token> do
  if index == List.length(parts) do
    return tokens
  end
  let text = List.get(parts, index)
  let stop = offset + String.length(text)
  let tokens = if stop == offset do
    tokens
  else
    List.append(tokens, Token { text: text, start: offset, stop: stop })
  end
  collect_tokens(parts, index + 1, stop + 1, tokens)
end

fn tokenize(body :: String) -> List<Token> do
  # Replacing each delimiter with one space keeps offsets in the original body.
  let normalized = body
    |> String.replace("=", " ")
    |> String.replace(",", " ")
    |> String.replace("\t", " ")
    |> String.replace("\r", " ")
    |> String.replace("\n", " ")
  collect_tokens(String.split(normalized, " "), 0, 0, List.new())
end

fn prefer(first :: Option<Match>, candidate :: Option<Match>) -> Option<Match> do
  case first do
    None -> candidate
    Some(current) ->
      case candidate do
        Some(other) when more_literals_win(current.winner.literal_count,
          other.winner.literal_count) -> candidate
        _ -> first
      end
  end
end

fn bind_field(candidate :: Option<Match>, value :: Value) -> Option<Match> do
  case candidate do
    Some(hit) -> Some(Match { winner: hit.winner, fields: Field(value, hit.fields) })
    _ -> None
  end
end

fn walk_int(edge :: Option<Trie>,
  body :: String,
  tokens :: List<Token>,
  index :: Int) -> Option<Match> do
  case edge do
    Some(child) ->
      case String.to_int(List.get(tokens, index).text) do
        Some(value) -> bind_field(walk(child, body, tokens, index + 1), Whole(value))
        _ -> None
      end
    _ -> None
  end
end

fn walk_float(edge :: Option<Trie>,
  body :: String,
  tokens :: List<Token>,
  index :: Int) -> Option<Match> do
  case edge do
    Some(child) ->
      case String.to_float(List.get(tokens, index).text) do
        Some(value) when value >= -1.7976931348623157e308 && value <= 1.7976931348623157e308 ->
          bind_field(walk(child, body, tokens, index + 1), Decimal(value))
        _ -> None
      end
    _ -> None
  end
end

fn walk_until(child :: Trie,
  body :: String,
  tokens :: List<Token>,
  start :: Int,
  anchor :: Int,
  best :: Option<Match>) -> Option<Match> do
  # Require a following literal and cap each hole at eight nonempty tokens.
  if anchor >= List.length(tokens) || anchor - start > 8 do
    return best
  end
  let token = List.get(tokens, anchor)
  let best = if Map.has_key(child.literals, token.text) do
    let candidate = walk(Map.get(child.literals, token.text), body, tokens, anchor + 1)
    case candidate do
      None -> best
      Some(_) ->
        let first = List.get(tokens, start)
        let last = List.get(tokens, anchor - 1)
        prefer(best, bind_field(candidate, Text(String.slice(body, first.start, last.stop))))
    end
  else
    best
  end
  walk_until(child, body, tokens, start, anchor + 1, best)
end

fn walk(node :: Trie, body :: String, tokens :: List<Token>, index :: Int) -> Option<Match> do
  if index == List.length(tokens) do
    return case node.terminal do
      Some(winner) -> Some(Match { winner: winner, fields: NoFields })
      _ -> None
    end
  end
  let token = List.get(tokens, index)
  let literal = if Map.has_key(node.literals, token.text) do
    walk(Map.get(node.literals, token.text), body, tokens, index + 1)
  else
    None
  end
  let best = prefer(literal, walk_int(node.integers, body, tokens, index))
  let best = prefer(best, walk_float(node.floats, body, tokens, index))
  let best = case node.words do
    Some(child) -> prefer(best, bind_field(walk(child, body, tokens, index + 1), Text(token.text)))
    None -> best
  end
  case node.untils do
    Some(child) -> prefer(best, walk_until(child, body, tokens, index, index + 1, None))
    None -> best
  end
end

pub fn match_body(trie :: Trie, body :: String) -> Option<Match> do
  walk(trie, body, tokenize(body), 0)
end
