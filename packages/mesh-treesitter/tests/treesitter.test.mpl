from Bindings.Treesitter import parse

fn expect_error(result :: Bytes!String, expected :: String) -> Unit do
  case result do
    Ok(_) -> assert(false)
    Err(error) -> assert_eq(error, expected)
  end
end

fn check_native_result() -> Unit!String do
  let source = Bytes.from_utf8("const width = 5;")
  let output = parse(source, 0, 16, 32, 100, 8192, 10000)?
  let text = Bytes.to_utf8(output)?
  let document = Json.parse(text)?
  assert_eq(Json.as_int(Json.object_get(document, "schema")?)?, 1)
  assert_eq(Json.as_string(Json.object_get(document, "language")?)?, "javascript")
  assert_eq(Json.as_int(Json.object_get(document, "source_bytes")?)?, 16)
  assert_eq(Json.as_bool(Json.object_get(document, "has_error")?)?, false)
  let facts = Json.object_get(document, "nodes")?
  let first = Json.array_get(facts, 0)?
  assert_eq(Json.as_string(Json.object_get(first, "kind")?)?, "program")
  assert_eq(Json.as_int(Json.object_get(first, "start_byte")?)?, 0)
  assert_eq(Json.as_int(Json.object_get(first, "end_byte")?)?, 16)
  // Retain the first result across a second native call on the same input.
  let again = parse(source, 0, 16, 32, 100, 8192, 10000)?
  assert_eq(Bytes.to_hex(output), Bytes.to_hex(again))
  assert_eq(Bytes.to_hex(source), Bytes.to_hex(Bytes.from_utf8("const width = 5;")))
  Ok(())
end

fn check_error_limits() -> Unit!String do
  let source = Bytes.from_utf8("const width = 5;")
  expect_error(parse(source, 5, 16, 32, 100, 8192, 10000), "invalid_language")
  expect_error(parse(source, 0, -1, 32, 100, 8192, 10000), "invalid_limits")
  expect_error(parse(source, 0, 16, 32, 100, 8192, 0), "invalid_limits")
  expect_error(parse(source, 0, 15, 32, 100, 8192, 10000), "input_limit")
  expect_error(parse(source, 0, 16, 1, 100, 8192, 10000), "depth_limit")
  expect_error(parse(source, 0, 16, 32, 1, 8192, 10000), "node_limit")
  expect_error(parse(source, 0, 16, 32, 100, 1, 10000), "output_limit")
  let bad = Bytes.from_hex("ff")?
  expect_error(parse(bad, 0, 1, 32, 100, 8192, 10000), "invalid_utf8")

  let empty = parse(Bytes.from_utf8(""), 0, 0, 1, 1, 4096, 10000)?
  let value = Json.parse(Bytes.to_utf8(empty)?)?
  assert_eq(Json.array_length(Json.object_get(value, "nodes")?)?, 1)
  Ok(())
end

fn verify(result :: Unit!String) do
  case result do
    Ok(_) -> ()
    Err(reason) -> panic(reason)
  end
end

test("native result carries Mesh-owned UTF-8 bytes and JSON") do
  verify(check_native_result())
end

test("native error strings and inclusive caps survive Result matching") do
  verify(check_error_limits())
end
