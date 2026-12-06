from Bindings.Treesitter import parse

fn fixture() -> String!String do
  let language = case Env.get("TREE_FIXTURE_LANGUAGE", "") do
    "javascript" -> 0
    "jsx" -> 1
    "typescript" -> 2
    "tsx" -> 3
    "swift" -> 4
    _ -> -1
  end
  let source = File.read(Env.get("TREE_FIXTURE_PATH", ""))?
  let bytes = parse(Bytes.from_utf8(source), language, 1048576, 128, 20000, 8388608, 10000)?
  Bytes.to_utf8(bytes)
end

fn main() do
  case fixture() do
    Ok(text) -> println(text)
    Err(error) -> panic(error)
  end
end
