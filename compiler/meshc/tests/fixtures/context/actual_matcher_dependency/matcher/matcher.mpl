from HoleClasses import HoleClass, redaction_stop, scalar_bound, typed_ends, ranked_wildcards
from MatchTokens import TextBody, Token, char_start, slice_text, token_at, tokenize
from ParserRuntime.Cursor import ScanInput, byte, find_literal, literal_at, min_int, scan_input

pub type Step do
  Literal(String)
  Wildcard(HoleClass)
end

pub struct Capture do
  text :: String
  start :: Int
  stop :: Int
end

pub struct Match do
  template_id :: Int
  captures :: List<Capture>
end

struct Terminal do
  template_id :: Int
  literals :: Int
end

struct LiteralPart do
  source :: ScanInput
  join_before :: Bool
  join_after :: Bool
end

type MatcherPart do
  LiteralToken(LiteralPart)
  TypedHole(HoleClass)
end

struct Node do
  id :: Int
  terminal :: Option<Terminal>
  literals :: Map<Int, Map<(String, Bool, Bool), (LiteralPart, Node)>>
  wildcards :: Map<HoleClass, Node>
  ranked_wildcards :: List<(HoleClass, Int)>
  has_joined_literal :: Bool
  has_prefix_literal :: Bool
  max_literals :: Int
end

pub struct Trie do
  root :: Node
  next_id :: Int
end

fn empty_node(id :: Int) -> Node do
  Node {
    id: id,
    terminal: None,
    literals: Map.new(),
    wildcards: Map.new(),
    ranked_wildcards: [],
    has_joined_literal: false,
    has_prefix_literal: false,
    max_literals: -1
  }
end

pub fn empty_trie() -> Trie do
  Trie { root: empty_node(0), next_id: 1 }
end

fn starts_with_hole(steps :: List<Step>) -> Bool do
  case steps do
    Wildcard(_) :: _ -> true
    Literal("") :: rest -> starts_with_hole(rest)
    _ -> false
  end
end

fn normalize(steps :: List<Step>,
  previous_hole :: Bool,
  parts :: List<MatcherPart>) -> List<MatcherPart>!String do
  if List.length(parts) > 128 do
    return Err("matcher template exceeds 128 steps")
  end
  case steps do
    [] -> Ok(parts)
    Wildcard(class) :: rest -> normalize(rest, true, parts ++ [TypedHole(class)])
    Literal("") :: rest -> normalize(rest, previous_hole, parts)
    Literal(text) :: rest ->
      let body = tokenize(text)?
      let next_hole = starts_with_hole(rest)
      let tokens = for index in 0..body.count do
        let token = List.get(body.tokens, index)
        LiteralToken(LiteralPart {
          source: scan_input(slice_text(body.source, token.start, token.stop)),
          join_before: previous_hole && index == 0 && token.start == 0,
          join_after: next_hole && index + 1 == body.count && token.stop == body.source.size
        })
      end
      normalize(rest, false, parts ++ tokens)
  end
end

fn count_literals(parts :: List<MatcherPart>, count :: Int) -> Int!String do
  case parts do
    [] -> Ok(count)
    LiteralToken(_) :: rest -> count_literals(rest, count + 1)
    TypedHole(HoleClass.Until) :: (LiteralToken(_) :: rest) -> count_literals(rest, count + 1)
    TypedHole(HoleClass.Until) :: _ -> Err("until requires a following literal token")
    TypedHole(HoleClass.Rest) :: (_ :: _) -> Err("rest must be the final step")
    TypedHole(_) :: rest -> count_literals(rest, count)
  end
end

fn insert_child(child :: Option<Node>,
  remaining :: List<MatcherPart>,
  terminal :: Terminal,
  next_id :: Int) -> (Node, Int) do
  case child do
    Some(existing) -> insert(existing, remaining, terminal, next_id)
    None -> insert(empty_node(next_id), remaining, terminal, next_id + 1)
  end
end

fn insert(node :: Node,
  parts :: List<MatcherPart>,
  terminal :: Terminal,
  next_id :: Int) -> (Node, Int) do
  let node = if terminal.literals > node.max_literals do
    %{node | max_literals: terminal.literals}
  else
    node
  end
  case parts do
    [] ->
      let winner = case node.terminal do
        Some(existing) when existing.template_id <= terminal.template_id -> existing
        _ -> terminal
      end
      (%{node | terminal: Some(winner)}, next_id)
    LiteralToken(part) :: remaining ->
      let first = byte(part.source, 0)
      let key = (slice_text(part.source, 0, part.source.size), part.join_before, part.join_after)
      let edges = if Map.has_key(node.literals, first) do
        Map.get(node.literals, first)
      else
        Map.new()
      end
      let existing = if Map.has_key(edges, key) do
        let (_, child) = Map.get(edges, key)
        Some(child)
      else
        None
      end
      let (child, next_id) = insert_child(existing, remaining, terminal, next_id)
      let edges = Map.put(edges, key, (part, child))
      (%{node |
          literals: Map.put(node.literals, first, edges),
          has_joined_literal: node.has_joined_literal || part.join_before,
          has_prefix_literal: node.has_prefix_literal || part.join_after
        },
        next_id)
    TypedHole(class) :: remaining ->
      let existing = if Map.has_key(node.wildcards, class) do
        Some(Map.get(node.wildcards, class))
      else
        None
      end
      let (child, next_id) = insert_child(existing, remaining, terminal, next_id)
      let wildcards = Map.put(node.wildcards, class, child)
      (%{node | wildcards: wildcards, ranked_wildcards: ranked_wildcards(Map.keys(wildcards))}, next_id)
  end
end

pub fn add_template(trie :: Trie, template_id :: Int, shape :: List<Step>) -> Trie!String do
  let parts = normalize(shape, false, [])?
  if List.length(parts) == 0 do
    return Err("matcher template has no steps")
  end
  let literals = count_literals(parts, 0)?
  let (root, next_id) = insert(trie.root,
    parts,
    Terminal { template_id: template_id, literals: literals },
    trie.next_id)
  Ok(Trie { root: root, next_id: next_id })
end

struct Span do
  start :: Int
  stop :: Int
end

struct Path do
  spans :: List<Span>
  order :: List<(Int, Int)>
end

struct Hit do
  terminal :: Terminal
  path :: Path
end

struct Search do
  seen :: Set<(Int, Int)>
  inline_from :: Map<(Int, Int), Int>
  best :: Option<Hit>
end

fn can_win(best :: Option<Hit>, literals :: Int) -> Bool do
  case best do
    Some(hit) -> literals >= hit.terminal.literals
    None -> literals >= 0
  end
end

fn compare_order(a :: List<(Int, Int)>, b :: List<(Int, Int)>) -> Int do
  case (a, b) do
    ([], []) -> 0
    ([], _) -> -1
    (_, []) -> 1
    ((a_edge, a_end) :: a_tail, (b_edge, b_end) :: b_tail) ->
      if a_edge != b_edge do
        a_edge - b_edge
      else if a_end != b_end do
        a_end - b_end
      else
        compare_order(a_tail, b_tail)
      end
  end
end

fn can_improve(best :: Option<Hit>, literals :: Int, path :: Path) -> Bool do
  case best do
    Some(hit) when literals == hit.terminal.literals -> compare_order(path.order,
      hit.path.order) <= 0
    _ -> can_win(best, literals)
  end
end

fn select(best :: Option<Hit>, terminal :: Terminal, path :: Path) -> Option<Hit> do
  case best do
    Some(hit) ->
      let order = compare_order(path.order, hit.path.order)
      if terminal.literals > hit.terminal.literals
        || (terminal.literals == hit.terminal.literals
          && (order < 0 || (order == 0 && terminal.template_id < hit.terminal.template_id))) do
        Some(Hit { terminal: terminal, path: path })
      else
        best
      end
    None -> Some(Hit { terminal: terminal, path: path })
  end
end

fn capture(path :: Path, rank :: Int, start :: Int, stop :: Int, prefer_longer :: Bool) -> Path do
  let end_order = if prefer_longer do
    -stop
  else
    stop
  end
  Path {
    spans: List.append(path.spans, Span { start: start, stop: stop }),
    order: List.append(path.order, (rank, end_order))
  }
end

fn exact_literal_group(inside :: Bool, joined :: Bool, prefix :: Bool, siblings :: Int) -> Bool do
  !inside && !joined && !prefix && siblings > 1
end

fn literal_fits(part :: LiteralPart,
  body :: TextBody,
  at :: Int,
  limit :: Int,
  inside :: Bool) -> Bool do
  let stop = at + part.source.size
  (!inside || part.join_before)
    && (stop == limit || (stop < limit && part.join_after))
    && literal_at(body.source, at, part.source)
end

fn walk_literal(part :: LiteralPart,
  child :: Node,
  body :: TextBody,
  index :: Int,
  at :: Int,
  limit :: Int,
  path :: Path,
  search :: Search) -> Search do
  let stop = at + part.source.size
  let next = if stop == limit do
    index + 1
  else
    index
  end
  let path = %{path | order: List.append(path.order, (0, -part.source.size))}
  walk(child, body, next, stop, true, path, search)
end

fn is_inline_anchor(child :: Node, body :: TextBody, at :: Int, limit :: Int) -> Bool do
  let first = byte(body.source, at)
  if !char_start(body.source, at) || !Map.has_key(child.literals, first) do
    return false
  end
  List.any(Map.values(Map.get(child.literals, first)),
    fn((part, _)) -> literal_fits(part, body, at, limit, true) end)
end

fn walk_inline_anchors(child :: Node,
  body :: TextBody,
  index :: Int,
  start :: Int,
  limit :: Int,
  capture_start :: Int,
  rank :: Int,
  path :: Path,
  search :: Search) -> Search do
  if !child.has_joined_literal || start >= limit || !can_win(search.best, child.max_literals) do
    return search
  end
  let key = (child.id, index)
  let scanned_from = if Map.has_key(search.inline_from, key) do
    Map.get(search.inline_from, key)
  else
    limit
  end
  if start >= scanned_from do
    return search
  end
  # For this node and token, earlier paths already tried the byte suffix
  # starting at scanned_from. Search only the newly reachable prefix.
  let search = %{search | inline_from: Map.put(search.inline_from, key, start)}
  let anchors = for stop in start..scanned_from when is_inline_anchor(child, body, stop, limit) do
    stop
  end
  List.reduce(anchors,
    search,
    fn current, stop -> walk(child,
      body,
      index,
      stop,
      false,
      capture(path, rank, capture_start, stop, false),
      current) end)
end

fn walk_until(child :: Node,
  body :: TextBody,
  index :: Int,
  at :: Int,
  rank :: Int,
  path :: Path,
  search :: Search) -> Search do
  let last = if index + 9 < body.count do
    index + 9
  else
    body.count
  end
  List.reduce(for anchor in index..last do
      anchor
    end,
    search,
    fn(current, anchor) do
      let token = List.get(body.tokens, anchor)
      let (start, stop) = if anchor == index do
        (at, at)
      else
        (token.start, List.get(body.tokens, anchor - 1).stop)
      end
      let current = if Map.has_key(child.literals, byte(body.source, start)) do
        walk(child, body, anchor, start, false, capture(path, rank, at, stop, false), current)
      else
        current
      end
      if anchor - index < 8 do
        walk_inline_anchors(child, body, anchor, start + 1, token.stop, at, rank, path, current)
      else
        current
      end
    end)
end

fn walk_hole_end(child :: Node,
  body :: TextBody,
  index :: Int,
  at :: Int,
  stop :: Int,
  rank :: Int,
  path :: Path,
  prefer_longer :: Bool,
  search :: Search) -> Search do
  let next = token_at(body, stop, index, body.count)
  walk(child, body, next, stop, false, capture(path, rank, at, stop, prefer_longer), search)
end

fn walk_word(child :: Node,
  body :: TextBody,
  index :: Int,
  at :: Int,
  limit :: Int,
  rank :: Int,
  path :: Path,
  search :: Search) -> Search do
  let search = if child.has_joined_literal do
    let marker = redaction_stop(body.source, at, limit)
    let first_anchor = if marker > at do
      marker
    else
      at + 1
    end
    walk_inline_anchors(child, body, index, first_anchor, limit, at, rank, path, search)
  else
    search
  end
  walk_hole_end(child, body, index, at, limit, rank, path, false, search)
end

fn first_inline_anchor(part :: LiteralPart,
  text :: String,
  body :: TextBody,
  at :: Int,
  limit :: Int,
  bound :: Int) -> Int do
  let last = limit - part.source.size
  if !part.join_before || last <= at do
    return at
  end
  if part.join_after do
    let window = min_int(limit, bound + part.source.size)
    case find_literal(body.source, at, text, 32, window) do
      Ok(stop) when stop <= bound -> stop
      _ -> at
    end
  else if last <= bound && literal_fits(part, body, last, limit, true) do
    last
  else
    at
  end
end

fn walk_scalar(class :: HoleClass,
  child :: Node,
  body :: TextBody,
  index :: Int,
  at :: Int,
  limit :: Int,
  rank :: Int,
  path :: Path,
  search :: Search) -> Search do
  let search = if child.has_joined_literal do
    let bound = scalar_bound(class, body.source, at, limit)
    if bound == at do
      return search
    end
    let edges = List.flatten(for group in Map.values(child.literals) do
      Map.to_list(group)
    end)
    List.reduce(edges,
      search,
      fn(current, entry) do
        let ((text, _, _), (part, next)) = entry
        if !can_win(current.best, next.max_literals) do
          return current
        end
        # Each literal gets one scan and one prefix check. An invalid prefix
        # at the first occurrence rules out that edge.
        let stop = first_inline_anchor(part, text, body, at, limit, bound)
        if stop > at && List.contains(typed_ends(class, body.source, at, stop), stop) do
          walk_literal(part,
            next,
            body,
            index,
            stop,
            limit,
            capture(path, rank, at, stop, false),
            current)
        else
          current
        end
      end)
  else
    search
  end
  if List.contains(typed_ends(class, body.source, at, limit), limit) do
    walk_hole_end(child, body, index, at, limit, rank, path, false, search)
  else
    search
  end
end

fn walk_wildcard(class :: HoleClass,
  child :: Node,
  body :: TextBody,
  index :: Int,
  at :: Int,
  token :: Token,
  rank :: Int,
  path :: Path,
  search :: Search) -> Search do
  if !can_win(search.best, child.max_literals) do
    return search
  end
  if class != HoleClass.Rest
    && class != HoleClass.Until
    && class != HoleClass.Word
    && index < body.count do
    let stop = redaction_stop(body.source, at, token.stop)
    if stop > at && (stop == token.stop || is_inline_anchor(child, body, stop, token.stop)) do
      return walk_hole_end(child, body, index, at, stop, rank, path, false, search)
    end
  end
  case class do
    HoleClass.Rest ->
      let stop = body.source.size
      walk(child, body, body.count, stop, false, capture(path, rank, at, stop, false), search)
    HoleClass.Until -> walk_until(child, body, index, at, rank, path, search)
    _ when index == body.count -> search
    HoleClass.Word -> walk_word(child, body, index, at, token.stop, rank, path, search)
    HoleClass.Integer | HoleClass.Decimal | HoleClass.Hex | HoleClass.Ip -> walk_scalar(class,
      child,
      body,
      index,
      at,
      token.stop,
      rank,
      path,
      search)
    _ ->
      List.reduce(typed_ends(class, body.source, at, token.stop),
        search,
        fn current, stop -> walk_hole_end(child,
          body,
          index,
          at,
          stop,
          rank,
          path,
          class == HoleClass.Time,
          current) end)
  end
end

fn walk(node :: Node,
  body :: TextBody,
  index :: Int,
  offset :: Int,
  after_literal :: Bool,
  path :: Path,
  search :: Search) -> Search do
  let token = if index < body.count do
    List.get(body.tokens, index)
  else
    Token { start: body.source.size, stop: body.source.size }
  end
  let at = if offset > token.start do
    offset
  else
    token.start
  end
  let position = (node.id, at)
  if !can_improve(search.best, node.max_literals, path) || Set.contains(search.seen, position) do
    return search
  end
  # Each trie node has one prefix. Endpoints reach a repeated byte cursor
  # in preference order, so the first arrival already searched that suffix.
  let search = %{search | seen: Set.add(search.seen, position)}
  let inside = at > token.start
  let first = byte(body.source, at)
  let search = if index == body.count do
    case node.terminal do
      Some(terminal) -> %{search | best: select(search.best, terminal, path)}
      None -> search
    end
  else if !(inside && after_literal) && Map.has_key(node.literals, first) do
    let group = Map.get(node.literals, first)
    # Whole-token siblings have exactly one possible key. Keep the bytewise
    # scan for joined literals, partial tokens, and single-edge groups.
    if exact_literal_group(inside, node.has_joined_literal, node.has_prefix_literal, Map.size(group)) do
      let key = (slice_text(body.source, at, token.stop), false, false)
      if Map.has_key(group, key) do
        let (part, child) = Map.get(group, key)
        if can_win(search.best, child.max_literals) do
          walk_literal(part, child, body, index, at, token.stop, path, search)
        else
          search
        end
      else
        search
      end
    else
      List.reduce(Map.values(group),
        search,
        fn(current, entry) do
          let (part, child) = entry
          if can_win(current.best, child.max_literals)
            && literal_fits(part, body, at, token.stop, inside) do
            walk_literal(part, child, body, index, at, token.stop, path, current)
          else
            current
          end
        end)
    end
  else
    search
  end
  if (inside && !after_literal) || Map.size(node.wildcards) == 0 do
    return search
  end
  List.reduce(node.ranked_wildcards,
    search,
    fn(current, edge) do
      let (class, rank) = edge
      walk_wildcard(class,
        Map.get(node.wildcards, class),
        body,
        index,
        at,
        token,
        rank,
        path,
        current)
    end)
end

pub fn match_body(trie :: Trie, text :: String) -> Option<Match>!String do
  let body = tokenize(text)?
  let path = Path { spans: [], order: [] }
  let search = walk(trie.root,
    body,
    0,
    0,
    false,
    path,
    Search { seen: Set.new(), inline_from: Map.new(), best: None })
  case search.best do
    Some(hit) ->
      let captures = for span in hit.path.spans do
        Capture {
          text: slice_text(body.source, span.start, span.stop),
          start: span.start,
          stop: span.stop
        }
      end
      Ok(Some(Match { template_id: hit.terminal.template_id, captures: captures }))
    None -> Ok(None)
  end
end
