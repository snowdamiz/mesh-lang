import Matcher
from Matcher import Step, Fields, Match, Trie, Value

fn step_from_text(text :: String) -> Step do
  case text do
    "@int" -> Step.CaptureInt
    "@float" -> Step.CaptureFloat
    "@word" -> Step.CaptureWord
    "@until" -> Step.CaptureUntil
    _ -> Step.Literal(text)
  end
end

fn read_lines(path :: String) -> Result<List<String>, String> do
  let contents = File.read(path)?
  if !String.ends_with(contents, "\n") do
    return Err("missing final newline in #{path}")
  end
  let lines = String.split(contents, "\n")
  Ok(List.take(lines, List.length(lines) - 1))
end

fn add_catalog(lines :: List<String>, index :: Int, trie :: Trie) -> Result<Trie, String> do
  if index == List.length(lines) do
    return Ok(trie)
  end
  let parts = String.split(List.get(lines, index), "\t")
  if List.length(parts) != 2 do
    return Err("bad template row #{index}")
  end
  case String.to_int(List.get(parts, 0)) do
    Some(id) when id == index + 1 ->
      let steps = List.map(String.split(List.get(parts, 1), " "), step_from_text)
      add_catalog(lines, index + 1, Matcher.add_template(trie, id, steps))
    _ -> Err("bad template ID at row #{index}")
  end
end

fn render_fields(fields :: Fields, row :: String) -> String do
  case fields do
    Fields.NoFields -> row
    Fields.Field(value, rest) ->
      let label = case value do
        Value.Whole(number) -> "i:#{number}"
        Value.Decimal(number) -> "f:#{number}"
        Value.Text(text) -> "s:#{text}"
      end
      render_fields(rest, "#{row}\t#{label}")
  end
end

fn render(outcome :: Option<Match>) -> String do
  case outcome do
    None -> "-"
    Some(hit) -> render_fields(hit.fields, "#{hit.winner.template_id}")
  end
end

fn replay(dir :: String, shard :: String) -> Result<String, String> do
  let catalog = read_lines("#{dir}/templates.tsv")?
  if List.length(catalog) != 500 do
    return Err("expected 500 templates")
  end
  let trie = add_catalog(catalog, 0, Matcher.empty_trie())?
  let lines = read_lines("#{dir}/#{shard}.log")?
  let expected = read_lines("#{dir}/#{shard}.tsv")?
  let count = List.length(lines)
  if count == 0 || List.length(expected) != count do
    return Err("line count differs from the manifest or is zero")
  end
  let started = Monotonic.now_nanos()
  let actual = for line in lines do
    render(Matcher.match_body(trie, line))
  end
  let elapsed = Monotonic.now_nanos() - started
  let misses = List.length(List.filter(actual, fn row -> row == "-" end))
  let errors = List.length(for i in 0..count when List.get(actual, i) != List.get(expected, i) do
    i
  end)
  let digest = Bytes.to_hex(Crypto.sha256(Bytes.from_utf8(String.join(actual, "\n") <> "\n")))
  Ok("simple #{count} #{count - misses} #{misses} #{errors} #{elapsed} #{digest}")
end

fn main() do
  let args = Env.args()
  if List.length(args) != 3 do
    println("error: expected corpus directory and shard number")
  else
    case replay(List.get(args, 1), List.get(args, 2)) do
      Ok(result) -> println(result)
      Err(reason) -> println("error: #{reason}")
    end
  end
end
