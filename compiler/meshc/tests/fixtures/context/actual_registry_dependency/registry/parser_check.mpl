from Parser import ParserInput, run
from ParserDraft import DraftTest, ParserDraft
from ParserResult import matches_expectation, same_json, same_sql_value
from ParserRuntime.ResultJson import result_json
from ParserRuntime.Transform import ParserContext
from ParserRuntime.Value import required, string_property
from ParserSql import CompiledParser, SqlField, compile_parser_sql
from Record import TemplateCapture
from RecordJson import JsonValue, encode_json_value, parse_json_value

pub struct PublishClickHouse do
  endpoint :: String
  user :: String
  password :: String
end

fn sql_string(text :: String) -> String do
  "unhex('" <> Bytes.to_hex(Bytes.from_utf8(text)) <> "')"
end

fn sql_input(input :: ParserInput, context :: ParserContext) -> String!String do
  let (kind, body, args, strings) = case input do
    TextInput(line) -> ("text", line, "[]", [])
    ObjectInput(object) -> ("object", encode_json_value(object)?, "[]", [])
    ArgsInput(capture) ->
      let args = encode_json_value(JsonArray(capture.args))?
      ("args", "", args, capture.strings)
  end
  let literals = String.join(List.map(strings, sql_string), ",")
  let has_keys = if Option.is_some(context.hash_keys) do
    "true"
  else
    "false"
  end
  Ok("""
parser_input AS (
  SELECT arrayJoin([(#{sql_string(kind)}, #{sql_string(body)}, #{sql_string(args)},
    CAST([#{literals}] AS Array(String)), #{context.syslog_year}::Int64, #{has_keys})]) AS input_,
    input_.1 AS parser_kind, input_.2 AS parser_body, input_.3 AS parser_args,
    input_.4 AS parser_strings, input_.5 AS parser_year, input_.6 AS parser_has_hash_keys
)
""")
end

fn projection(field :: SqlField, index :: Int) -> String do
  let value = field.value_sql
  let encoded = case field.kind do
    "float" -> "lower(leftPad(hex(reinterpretAsUInt64(#{value})), 16, '0'))"
    "int" -> "toString(#{value})"
    "timestamp" -> "toString(#{value})"
    _ -> value
  end
  "#{field.status_sql} AS s#{index}, #{encoded} AS v#{index}, #{field.detail_sql} AS d#{index}"
end

fn clickhouse_row(config :: PublishClickHouse,
  project :: Int,
  plan :: CompiledParser,
  input :: ParserInput,
  context :: ParserContext) -> JsonValue!String do
  let cte = sql_input(input, context)?
  let columns = for index in 0..List.length(plan.fields) do
    projection(List.get(plan.fields, index), index)
  end
  let projections = [plan.matched_sql <> " AS matched"] ++ columns
  let available = plan.with_sql <> ",\n" <> cte
  let sql = available
    <> "SELECT "
    <> String.join(projections, ", ")
    <> " FROM "
    <> plan.from_sql
    <> "\nFORMAT JSONEachRow"
  let request = Http.build(:post, config.endpoint)
    |> Http.header("X-ClickHouse-User", config.user)
    |> Http.header("X-ClickHouse-Key", config.password)
    |> Http.query("SQL_bind_project", "#{project}")
    |> Http.query("quota_key", "#{project}")
    |> Http.query("readonly", "1")
    |> Http.query("wait_end_of_query", "1")
    |> Http.query("max_execution_time", "15")
    |> Http.query("max_threads", "2")
    |> Http.query("param_bind_parser_spec", plan.spec_hex)
    |> Http.max_redirects(0)
    |> Http.timeout(20000)
    |> Http.max_response_bytes(1048576)
    |> Http.body(sql)
  let request = if plan.uses_hash do
    let (edge, server) = case context.hash_keys do
      Some((edge, server)) -> (Bytes.to_hex(edge), Bytes.to_hex(server))
      None -> ("", "")
    end
    request
      |> Http.query("param_bind_parser_edge", edge)
      |> Http.query("param_bind_parser_server", server)
  else
    request
  end
  case Http.send(request) do
    Ok(response) ->
      if response.status != 200 || Map.has_key(response.headers, "x-clickhouse-exception-code") do
        return Err("ClickHouse parser test query failed")
      end
      parse_json_value(response.body)
    Err(_) -> Err("ClickHouse parser test request failed")
  end
end

fn compare_projection(field :: SqlField,
  index :: Int,
  mesh :: JsonValue,
  sql :: JsonValue) -> Unit!String do
  let status = string_property(mesh, "status")?
  let actual_status = string_property(sql, "s#{index}")?
  let actual_value = required(sql, "v#{index}")?
  let actual_detail = required(sql, "d#{index}")?
  if status != actual_status do
    return Err("ClickHouse field status differs")
  end
  if status == "ok" do
    let kind = string_property(mesh, "type")?
    let expected = required(mesh, "value")?
    if field.kind != kind || !(same_sql_value(kind, expected, actual_value)?) do
      return Err("ClickHouse typed value differs")
    end
  else if !same_json(actual_value, JsonNull) do
    return Err("ClickHouse returned a value for a non-success field")
  end
  let detail = case status do
    "redacted" -> required(mesh, "token")?
    "parse_error" -> required(mesh, "code")?
    _ -> JsonNull
  end
  if !same_json(detail, actual_detail) do
    return Err("ClickHouse field detail differs")
  end
  Ok(())
end

pub fn compare_sql(plan :: CompiledParser, fields :: JsonValue, sql :: JsonValue) -> Unit!String do
  case required(sql, "matched")? do
    JsonBool(true) -> ()
    JsonNumber("1") -> ()
    _ -> return Err("ClickHouse match differs")
  end
  let mesh_fields = case fields do
    JsonObject(entries) -> entries
    _ -> return Err("invalid Mesh field results")
  end
  let count = List.length(plan.fields)
  let sql_columns = case sql do
    JsonObject(entries) -> List.length(entries)
    _ -> 0
  end
  if List.length(mesh_fields) != count || sql_columns != count * 3 + 1 do
    return Err("ClickHouse field count differs")
  end
  for index in 0..count do
    let field = List.get(plan.fields, index)
    let (name, expected) = List.get(mesh_fields, index)
    if field.name != name do
      return Err("ClickHouse field order differs")
    end
    case compare_projection(field, index, expected, sql) do
      Ok(_) -> ()
      Err(reason) -> return Err(reason <> " for " <> name)
    end
  end
  Ok(())
end

pub fn sql_refusal_allowed(has_json_hole :: Bool, reason :: String) -> Bool do
  has_json_hole && String.starts_with(reason, "unsupported_json_hole:")
end

fn compile_sql(raw :: String, has_json_hole :: Bool) -> Option<CompiledParser>!String do
  case compile_parser_sql(raw) do
    Ok(plan) ->
      if has_json_hole do
        Err("ClickHouse compiled a balanced JSON hole")
      else
        Ok(Some(plan))
      end
    Err(reason) ->
      if sql_refusal_allowed(has_json_hole, reason) do
        Ok(None)
      else
        Err("ClickHouse parser compilation failed")
      end
  end
end

fn mesh_fields(result :: JsonValue) -> JsonValue!String do
  case required(result, "matched")? do
    JsonBool(true) -> required(result, "fields")
    _ -> Err("Mesh did not match")
  end
end

fn test_input(draft :: ParserDraft, test_case :: DraftTest) -> ParserInput!String do
  case (draft.kind, test_case.sample) do
    ("text", JsonString(line)) -> Ok(TextInput(line))
    ("object", JsonObject(_)) -> Ok(ObjectInput(test_case.sample))
    ("args", JsonArray(args)) -> Ok(ArgsInput(TemplateCapture {
      strings: draft.strings,
      args: args
    }))
    _ -> Err("invalid parser test input")
  end
end

fn check_mesh(draft :: ParserDraft,
  test_case :: DraftTest,
  context :: ParserContext) -> JsonValue!String do
  let input = test_input(draft, test_case)?
  let result = run(draft.mesh, input, context)
  let output = result_json(result)
  let fields = mesh_fields(output)?
  for (name, expected) in test_case.expect do
    let field = required(fields, name)?
    if !(matches_expectation(field, expected)?) do
      return Err("Mesh expectation differs for " <> name)
    end
  end
  Ok(fields)
end

## Run every embedded Mesh test before performing any ClickHouse I/O.
## The returned field results are the full, ordered parity oracle.
pub fn check_mesh_tests(
  draft :: ParserDraft,
  context :: ParserContext) -> List<JsonValue>!String do
  if List.length(draft.tests) == 0 do
    return Err("parser spec needs at least one test")
  end
  let mesh = for index in 0..List.length(draft.tests) do
    case check_mesh(draft, List.get(draft.tests, index), context) do
      Ok(fields) -> fields
      Err(reason) -> return Err("parser test #{index + 1}: " <> reason)
    end
  end
  Ok(mesh)
end

pub fn check_tests(clickhouse :: PublishClickHouse,
  project :: Int,
  draft :: ParserDraft,
  raw :: String,
  context :: ParserContext) -> Unit!String do
  let mesh = check_mesh_tests(draft, context)?
  case compile_sql(raw, draft.has_json_hole)? do
    None -> Ok(())
    Some(plan) ->
      for index in 0..List.length(draft.tests) do
        let input = test_input(draft, List.get(draft.tests, index))?
        let row = clickhouse_row(clickhouse, project, plan, input, context)?
        case compare_sql(plan, List.get(mesh, index), row) do
          Ok(_) -> ()
          Err(reason) -> return Err("parser test #{index + 1}: " <> reason)
        end
      end
      Ok(())
  end
end
