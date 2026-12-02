from RecordJson import JsonValue, encode_json_value, parse_json_value
from ParserSql.JsonSql import json_sql
from ParserSql.ValuesSql import values_sql
from ParserSql.TimeSql import time_sql
from ParserSql.TextSql import text_sql

pub struct SqlField do
  name :: String
  kind :: String
  value_sql :: String
  status_sql :: String
  detail_sql :: String
end

pub struct CompiledParser do
  with_sql :: String
  from_sql :: String
  matched_sql :: String
  fields :: List<SqlField>
  spec_hex :: String
  uses_hash :: Bool
end

struct MatchSql do
  kind :: String
  bindings :: List<String>
  predicate :: String
  holes :: Map<String, (Int, String)>
  arg_count :: Int
end

fn check_members(entries :: List<(String, JsonValue)>, seen :: Set<String>) -> Unit!String do
  if List.length(entries) == 0 do
    return Ok(())
  end
  let (key, child) = List.head(entries)
  if Set.contains(seen, key) do
    return Err("duplicate_spec_key: " <> key)
  end
  check_unique_keys(child)?
  check_members(List.tail(entries), Set.add(seen, key))
end

fn check_unique_keys(value :: JsonValue) -> Unit!String do
  case value do
    JsonObject(entries) -> check_members(entries, Set.new())
    JsonArray(items) ->
      for item in items do
        check_unique_keys(item)?
      end
      Ok(())
    _ -> Ok(())
  end
end

fn property(value :: JsonValue, key :: String) -> Option<JsonValue> do
  case value do
    JsonObject(entries) ->
      List.reduce(entries,
        None,
        fn(chosen, entry) do
          let (name, item) = entry
          if name == key do
            Some(item)
          else
            chosen
          end
        end)
    _ -> None
  end
end

fn required(value :: JsonValue, key :: String) -> JsonValue!String do
  Option.ok_or(property(value, key), "missing " <> key)
end

fn string(value :: JsonValue) -> String!String do
  case value do
    JsonString(text) -> Ok(text)
    _ -> Err("expected string")
  end
end

fn read_string(value :: JsonValue, key :: String) -> String!String do
  let member = required(value, key)?
  string(member)
end

fn default_string(value :: JsonValue, key :: String, fallback :: String) -> String!String do
  case property(value, key) do
    None -> Ok(fallback)
    Some(member) -> string(member)
  end
end

fn array(value :: JsonValue) -> List<JsonValue>!String do
  case value do
    JsonArray(values) -> Ok(values)
    _ -> Err("expected array")
  end
end

fn read_array(value :: JsonValue, key :: String) -> List<JsonValue>!String do
  let member = required(value, key)?
  array(member)
end

fn number(value :: JsonValue) -> String!String do
  case value do
    JsonNumber(text) -> Ok(text)
    _ -> Err("expected number")
  end
end

fn integer(value :: JsonValue) -> Int!String do
  let token = number(value)?
  let parts = String.split(String.to_lower(token), "e")
  let coefficient = String.split(List.head(parts), ".")
  let head = List.head(coefficient)
  let negative = String.starts_with(head, "-")
  let whole = if negative do
    String.slice(head, 1, String.length(head))
  else
    head
  end
  let fraction = if List.length(coefficient) == 2 do
    List.get(coefficient, 1)
  else
    ""
  end
  let digits = Regex.replace(~r/^0+/, whole <> fraction, "")
  if digits == "" do
    return Ok(0)
  end
  let exponent = if List.length(parts) == 2 do
    Option.ok_or(String.to_int(List.get(parts, 1)), "integer exponent out of range")?
  else
    0
  end
  let width = String.length(token)
  if exponent < 0 - width || exponent > width + 19 do
    return Err("integer exponent out of range")
  end
  let shift = exponent - String.length(fraction)
  let end_at = String.length(digits) + shift
  let significant = Regex.replace(~r/0+$/, digits, "")
  if end_at < String.length(significant) || end_at > 19 do
    return Err("expected an int64")
  end
  let sign = if negative do
    "-"
  else
    ""
  end
  let exact = sign <> String.slice(digits, 0, end_at) <> String.repeat("0", shift)
  Option.ok_or(String.to_int(exact), "expected an int64")
end

fn spec_string(path :: String) -> String do
  "JSONExtractString(bps_spec," <> path <> ")"
end

fn args_strings() -> String do
  "JSONExtract(bps_spec,'match','strings','Array(String)')"
end

fn check_path(path :: String) -> Unit!String do
  for part in String.split(path, ".") do
    if part == "" do
      return Err("empty path component")
    end
  end
  Ok(())
end

fn check_hole(kind :: String) -> Unit!String do
  case kind do
    "json" -> Err("unsupported_json_hole: ClickHouse cannot scan a balanced JSON text hole")
    "word" -> Ok(())
    "int" -> Ok(())
    "float" -> Ok(())
    "uuid" -> Ok(())
    "hex" -> Ok(())
    "ip" -> Ok(())
    "time" -> Ok(())
    "quoted" -> Ok(())
    "until" -> Ok(())
    "rest" -> Ok(())
    _ -> Err("unknown hole class")
  end
end

fn segments_sql(segments :: List<JsonValue>,
  prefix :: String,
  position :: Int,
  holes :: Map<String, (Int, String)>,
  terms :: List<String>) -> (Map<String, (Int, String)>, List<String>)!String do
  if List.length(segments) == 0 do
    return Ok((holes, List.reverse(terms)))
  end
  let segment = List.head(segments)
  let rest = List.tail(segments)
  case property(segment, "lit") do
    Some(value) ->
      let literal = string(value)?
      if literal == "" do
        return Err("empty literal")
      end
      let sql = "('lit'," <> spec_string("#{prefix},#{position},'lit'") <> ",'')"
      segments_sql(rest, prefix, position + 1, holes, [sql] ++ terms)
    None ->
      let name = read_string(segment, "hole")?
      let kind = default_string(segment, "class", "word")?
      check_hole(kind)?
      if Map.has_key(holes, name) do
        return Err("duplicate hole: " <> name)
      end
      let next_literal = List.length(rest) > 0 && Option.is_some(property(List.head(rest), "lit"))
      if kind == "until" && !next_literal do
        return Err("until hole needs a following literal")
      end
      if kind == "rest" && List.length(rest) > 0 do
        return Err("rest hole must be last")
      end
      let delimiter = if next_literal do
        spec_string("#{prefix},#{position + 1},'lit'")
      else
        "''"
      end
      let sql = "('#{kind}','',#{delimiter})"
      let next_holes = Map.put(holes, name, (Map.size(holes) + 1, kind))
      segments_sql(rest, prefix, position + 1, next_holes, [sql] ++ terms)
  end
end

fn text_match(container :: JsonValue, prefix :: String, body :: String) -> MatchSql!String do
  let segments = read_array(container, "segments")?
  if List.length(segments) == 0 do
    return Err("empty text pattern")
  end
  let (holes, terms) = segments_sql(segments, prefix, 1, Map.new(), [])?
  let scan = "bps_scan(#{body}, [" <> String.join(terms, ",") <> "]) AS bps_capture_result"
  Ok(MatchSql {
    kind: "text",
    bindings: [scan, "bps_inner_bytes(#{body}) AS bps_inner_marks"],
    predicate: "bps_capture_result.2 != 0 AND bps_capture_result.1 = length(#{body}) + 1",
    holes: holes,
    arg_count: 0
  })
end

fn object_match(pattern :: JsonValue) -> MatchSql!String do
  let shape = read_array(pattern, "shape")?
  if List.length(shape) == 0 do
    return Err("empty object shape")
  end
  for entry in shape do
    let path = string(entry)?
    check_path(path)?
  end
  let body = "bps_tokens(parser_body) AS bps_body_tokens"
  let checks = "bps_body_tokens[1] = '{' AND bps_valid_tokens(bps_body_tokens) AND "
    <> "length(arrayStringConcat(bps_body_tokens)) <= 65536 AND "
    <> "arrayAll(path -> NOT empty(bps_path(bps_body_tokens,path)), JSONExtract(bps_spec,'match','shape','Array(String)'))"
  case property(pattern, "message") do
    None ->
      Ok(MatchSql {
        kind: "object",
        bindings: [body],
        predicate: checks,
        holes: Map.new(),
        arg_count: 0
      })
    Some(message) ->
      let path = read_string(message, "path")?
      check_path(path)?
      let message_tokens = "bps_path(bps_body_tokens,"
        <> spec_string("'match','message','path'")
        <> ") AS bps_message_tokens"
      let message_text = "JSONExtractString(bps_message_tokens[1]) AS bps_message"
      let compiled = text_match(message, "'match','message','segments'", "bps_message")?
      Ok(MatchSql {
        kind: "object",
        bindings: [body, message_tokens, message_text] ++ compiled.bindings,
        predicate: checks
          <> " AND startsWith(bps_message_tokens[1], unhex('22')) AND "
          <> compiled.predicate,
        holes: compiled.holes,
        arg_count: 0
      })
  end
end

fn args_match(pattern :: JsonValue) -> MatchSql!String do
  let literals = read_array(pattern, "strings")?
  if List.length(literals) == 0 do
    return Err("empty args template")
  end
  for literal in literals do
    let _ = string(literal)?
  end
  let count = List.length(literals) - 1
  Ok(MatchSql {
    kind: "args",
    bindings: [
      "bps_tokens(parser_args) AS bps_args_tokens",
      "bps_children(bps_args_tokens) AS bps_args"
    ],
    predicate: "parser_strings = "
      <> args_strings()
      <> " AND bps_args_tokens[1] = '[' AND bps_valid_tokens(bps_args_tokens)"
      <> " AND length(bps_args) = #{count}"
      <> " AND length(arrayStringConcat(bps_args_tokens)) + bps_args_strings_size(parser_strings) + 3 <= 65536",
    holes: Map.new(),
    arg_count: count
  })
end

fn compile_match(pattern :: JsonValue) -> MatchSql!String do
  let kind = read_string(pattern, "kind")?
  case kind do
    "text" -> text_match(pattern, "'match','segments'", "parser_body")
    "object" -> object_match(pattern)
    "args" -> args_match(pattern)
    _ -> Err("unknown match kind")
  end
end

fn field_source(compiled :: MatchSql,
  source :: JsonValue,
  path :: String) -> (String, String)!String do
  if Option.is_some(property(source, "hole")) do
    let name = read_string(source, "hole")?
    if !Map.has_key(compiled.holes, name) do
      return Err("unknown hole: " <> name)
    end
    let (index, kind) = Map.get(compiled.holes, name)
    let quoted = if kind == "quoted" do
      "true"
    else
      "false"
    end
    return Ok(("bps_hole_value(bps_capture_result.3[#{index}],bps_inner_marks,#{quoted})", kind))
  end
  if compiled.kind == "object" do
    let key = read_string(source, "path")?
    check_path(key)?
    return Ok(("bps_raw_value(bps_path(bps_body_tokens,"
        <> spec_string(path <> ",'from','path'")
        <> "))",
      ""))
  end
  if compiled.kind != "args" do
    return Err("expected hole binding")
  end
  let entry = required(source, "arg")?
  let index = integer(entry)?
  if index < 0 || index >= compiled.arg_count do
    Err("arg outside template")
  else
    Ok(("bps_raw_value(bps_args[#{index + 1}])", ""))
  end
end

fn convert(kind :: String,
  value :: String,
  explicit :: String,
  text_match :: String) -> String!String do
  case kind do
    "string" ->
      if explicit == "true" do
        Ok("bps_cast_string(#{value})")
      else
        Ok("bps_to_string(#{value},false)")
      end
    "int" ->
      if explicit == "true" do
        Ok("bps_cast_int(bps_json_number_value(#{value}))")
      else
        Ok("bps_to_int(bps_json_number_value(#{value}),false)")
      end
    "float" -> Ok("bps_to_float(bps_json_number_value(#{value}),#{explicit})")
    "bool" -> Ok("bps_convert_bool(#{value},#{explicit})")
    "json" -> Ok("bps_to_json(#{value},#{explicit})")
    "enum" -> Ok("bps_to_enum(#{value})")
    "timestamp" -> Ok("bps_to_time(#{value},parser_year,#{text_match})")
    _ -> Err("unknown field type")
  end
end

fn unit_factor(name :: String) -> (String, Int)!String do
  case name do
    "ns" -> Ok(("time", 1))
    "us" -> Ok(("time", 1000))
    "ms" -> Ok(("time", 1000000))
    "s" -> Ok(("time", 1000000000))
    "m" -> Ok(("time", 60000000000))
    "h" -> Ok(("time", 3600000000000))
    "d" -> Ok(("time", 86400000000000))
    "B" -> Ok(("bytes", 1))
    "KB" -> Ok(("bytes", 1000))
    "MB" -> Ok(("bytes", 1000000))
    "GB" -> Ok(("bytes", 1000000000))
    "TB" -> Ok(("bytes", 1000000000000))
    "KiB" -> Ok(("bytes", 1024))
    "MiB" -> Ok(("bytes", 1048576))
    "GiB" -> Ok(("bytes", 1073741824))
    "TiB" -> Ok(("bytes", 1099511627776))
    _ -> Err("unknown unit")
  end
end

fn scale_expr(number :: String,
  factor :: JsonValue,
  path :: String,
  key :: String) -> String!String do
  let parsed = integer(factor)?
  if parsed == 0 do
    return Err("scale factor must be nonzero")
  end
  let factor_sql = "bps_read_float(JSONExtractRaw(bps_spec,#{path},'#{key}'))"
  let action = if key == "div" do
    "true"
  else
    "false"
  end
  Ok("bps_scale(#{number},#{factor_sql},#{action})")
end

fn compile_scale(op :: JsonValue,
  value :: String,
  path :: String,
  check_int :: Bool) -> String!String do
  let number = if check_int do
    "bps_int_hole_scale_float(#{value})"
  else
    "bps_to_float(#{value},true)"
  end
  case (property(op, "mul"), property(op, "div")) do
    (Some(factor), None) -> scale_expr(number, factor, path, "mul")
    (None, Some(factor)) -> scale_expr(number, factor, path, "div")
    _ -> Err("scale requires exactly one factor")
  end
end

fn gcd(left :: Int, right :: Int) -> Int do
  if right == 0 do
    left
  else
    gcd(right, left % right)
  end
end

fn compile_unit(op :: JsonValue, value :: String) -> String!String do
  let from = read_string(op, "from")?
  let to = read_string(op, "to")?
  let (source, numerator) = unit_factor(from)?
  let (target, denominator) = unit_factor(to)?
  if source != target do
    return Err("mixed unit dimensions")
  end
  let common = gcd(numerator, denominator)
  let multiplier = numerator / common
  let divisor = denominator / common
  let number = "bps_to_float(#{value},true)"
  let product = if multiplier == 1 do
    number
  else
    "bps_scale(#{number},toFloat64(#{multiplier}),false)"
  end
  if divisor == 1 do
    Ok(product)
  else
    Ok("bps_scale(#{product},toFloat64(#{divisor}),true)")
  end
end

fn compile_time(op :: JsonValue, value :: String, path :: String) -> String!String do
  let format = default_string(op, "format", "auto")?
  if !List.contains([
      "auto",
      "iso8601",
      "rfc3339",
      "rfc2822",
      "syslog",
      "apache",
      "unix_s",
      "unix_ms",
      "unix_us",
      "unix_ns"
    ],
    format) do
    return Err("unknown timestamp format")
  end
  case format do
    "unix_s" -> Ok("bps_unix_timestamp(bps_unix_seconds(#{value}))")
    "unix_ms" -> Ok("bps_unix_timestamp(bps_to_int(#{value},true))")
    "unix_us" -> Ok("bps_unix_timestamp(bps_div_time(bps_to_int(#{value},true),1000))")
    "unix_ns" -> Ok("bps_unix_timestamp(bps_div_time(bps_to_int(#{value},true),1000000))")
    _ ->
      let format_sql = spec_string(path <> ",'format'")
      Ok("bps_parse_time_explicit(#{value},#{format_sql},parser_year)")
  end
end

fn compile_mask(op :: JsonValue, value :: String, path :: String) -> String!String do
  let mode = default_string(op, "mode", "token")?
  case mode do
    "token" ->
      let kind = spec_string(path <> ",'kind'")
      Ok("bps_value('redacted',concat('<',if(empty(#{kind}),'redacted',#{kind}),'>'))")
    "ip_prefix" -> Ok("bps_mask_ip(#{value})")
    _ -> Err("unknown mask mode")
  end
end

fn compile_transform(op :: JsonValue,
  name :: String,
  value :: String,
  field :: String,
  index :: Int,
  check_scale_int :: Bool) -> String!String do
  let path = "#{field},'transforms',#{index}"
  case name do
    "cast" ->
      let kind = read_string(op, "to")?
      if kind == "timestamp" || kind == "enum" do
        return Err("invalid cast target")
      end
      let expression = convert(kind, value, "true", "false")?
      Ok("bps_cast_error(#{expression})")
    "scale" -> compile_scale(op, value, path, check_scale_int)
    "unit" -> compile_unit(op, value)
    "parse_time" -> compile_time(op, value, path)
    "lower" -> Ok("bps_lower(#{value})")
    "enum_map" ->
      let fallback = spec_string(path <> ",'default'")
      Ok("bps_enum_map(#{value},JSONExtract(bps_spec,#{path},'map','Map(String,String)'),#{fallback})")
    "hash" ->
      let kind = spec_string(path <> ",'kind'")
      let pii = spec_string(field <> ",'pii'")
      let label = "multiIf(NOT empty(#{kind}),#{kind},NOT empty(#{pii}) AND #{pii} != 'none',#{pii},'hash')"
      let digest = "lower(hex(HMAC('sha256',HMAC('sha256',hash_input.2,unhex({bind_parser_edge:String})),unhex({bind_parser_server:String}))))"
      Ok("arrayMap(hash_input -> multiIf(hash_input.1 = 'hashed',hash_input,"
        <> "parser_has_hash_keys AND hash_input.1 = 'string',"
        <> "bps_value('hashed',concat('<',#{label},':',left(#{digest},16),'>')),"
        <> "bps_error('type_mismatch')), [bps_to_string(#{value},true)])[1]")
    "mask" -> compile_mask(op, value, path)
    "drop" -> Ok("bps_value('dropped','')")
    _ -> Err("unknown transform")
  end
end

fn pipeline(ops :: List<JsonValue>,
  path :: String,
  index :: Int,
  value :: String,
  steps :: List<String>,
  uses_hash :: Bool,
  check_scale_int :: Bool) -> (String, List<String>, Bool)!String do
  if List.length(ops) == 0 do
    return Ok((value, List.reverse(steps), uses_hash))
  end
  let op = List.head(ops)
  let name = read_string(op, "op")?
  let expr = compile_transform(op, name, value, path, index, check_scale_int)?
  let alias = "#{value}_next"
  let term = "bps_then(#{value},#{expr}) AS #{alias}"
  pipeline(List.tail(ops),
    path,
    index + 1,
    alias,
    [term] ++ steps,
    uses_hash || name == "hash",
    check_scale_int)
end

fn typed_value(kind :: String, field :: String) -> String do
  case kind do
    "int" -> "toInt64OrNull(#{field}.2)"
    "timestamp" -> "toInt64OrNull(#{field}.2)"
    "float" -> "reinterpretAsFloat64(#{field}.2)"
    "bool" -> "CAST(#{field}.2 = 'true','Bool')"
    _ -> "#{field}.2"
  end
end

fn compile_field(value :: JsonValue,
  compiled :: MatchSql,
  index :: Int) -> (SqlField, List<String>, Bool)!String do
  let path = "'fields',#{index}"
  let name = read_string(value, "name")?
  let kind = read_string(value, "type")?
  let source = required(value, "from")?
  let (raw, hole_kind) = field_source(compiled, source, path)?
  let ops = case property(value, "transforms") do
    None -> []
    Some(entry) -> array(entry)?
  end
  let no_transforms = List.length(ops) == 0
  let int_hole = hole_kind == "int"
  # String targets keep the lexeme, and a leading cast selects its own conversion.
  let check_int = if int_hole && kind != "string" do
    no_transforms || read_string(List.head(ops), "op")? != "cast"
  else
    false
  end
  let start = "bps_field_#{index}"
  let (last, definitions, uses_hash) = pipeline(ops,
    path,
    1,
    start,
    [],
    false,
    int_hole && kind != "string" && !check_int)?
  let is_hole = hole_kind != ""
  # Direct unix_s consumes the original decimal text before any Float64 conversion.
  let direct_float_to_int = hole_kind == "float" && kind == "int" && no_transforms
  let text_source = if is_hole do
    "true"
  else
    "false"
  end
  let conversion = convert(kind, last, "false", text_source)?
  let converted = if is_hole
    && !direct_float_to_int
    && no_transforms
    && List.contains(["int", "float", "bool"], kind) do
    "bps_cast_error(#{conversion})"
  else
    conversion
  end
  let finished = "#{start}_result"
  let redacted = "bps_redact(#{raw},'#{kind}')"
  let prepared = if check_int do
    "bps_check_int_hole(#{redacted})"
  else if direct_float_to_int do
    "bps_read_float_hole(#{redacted})"
  else
    redacted
  end
  let initial = "#{prepared} AS #{start}"
  let final = "if(#{last}.1 IN ('pseudonym','hashed'),bps_finish_token(#{last},'#{kind}'),"
    <> "bps_then(#{last},#{converted})) AS #{finished}"
  let typed_expr = typed_value(kind, finished)
  let field = SqlField {
    name: name,
    kind: kind,
    status_sql: "if(#{finished}.1 = '#{kind}','ok',#{finished}.1)",
    value_sql: "if(bps_matched AND #{finished}.1 = '#{kind}',#{typed_expr},NULL)",
    detail_sql: "if(bps_matched AND #{finished}.1 IN ('redacted','parse_error'),#{finished}.2,NULL)"
  }
  Ok((field, [initial] ++ definitions ++ [final], uses_hash))
end

fn compile_fields(values :: List<JsonValue>,
  compiled :: MatchSql,
  result :: List<SqlField>,
  steps :: List<List<String>>,
  names :: Set<String>,
  uses_hash :: Bool) -> (List<SqlField>, List<List<String>>, Bool)!String do
  if List.length(values) == 0 do
    return Ok((List.reverse(result), steps, uses_hash))
  end
  let (field, definitions, hashing) = compile_field(List.head(values),
    compiled,
    List.length(result) + 1)?
  if Set.contains(names, field.name) do
    return Err("duplicate field: " <> field.name)
  end
  compile_fields(List.tail(values),
    compiled,
    [field] ++ result,
    [definitions] ++ steps,
    Set.add(names, field.name),
    uses_hash || hashing)
end

fn field_parameter(field :: JsonValue) -> JsonValue do
  case field do
    JsonObject(entries) ->
      let runtime_entries = List.filter(entries,
        fn(entry) do
          let (key, _) = entry
          List.contains(["from", "pii", "transforms"], key)
        end)
      JsonObject(runtime_entries)
    _ -> field
  end
end

# ClickHouse expands WITH aliases into each use. Project each scanner and field
# step once so a long transform chain stays within the default query-tree limit.
fn project_stages(compiled :: MatchSql, fields :: List<List<String>>) -> String do
  let depth = List.reduce(fields,
    0,
    fn(longest, steps) do
      let width = List.length(steps)
      if width > longest do
        width
      else
        longest
      end
    end)
  let field_stages = for index in 0..depth do
    let active = List.filter(fields, fn steps -> List.length(steps) > index end)
    List.map(active, fn steps -> List.get(steps, index) end)
  end
  let match_stages = List.map(compiled.bindings, fn expr -> [expr] end)
  let matched = "(parser_kind = '#{compiled.kind}' AND ("
    <> compiled.predicate
    <> ")) AS bps_matched"
  let stages = match_stages ++ [[matched]] ++ field_stages
  List.reduce(stages,
    "parser_input",
    fn(input, expressions) do "(SELECT *, "
      <> String.join(expressions, ",\n")
      <> "\nFROM "
      <> input
      <> ")" end)
end

# The caller supplies the fixed input columns and binds the parameters. All
# interpolated SQL grammar is compiler-owned, including aliases and operators.
pub fn compile_parser_sql(spec :: String) -> CompiledParser!String do
  let value = parse_json_value(spec)?
  check_unique_keys(value)?
  let version = required(value, "spec_version")?
  let format_version = integer(version)?
  if format_version != 1 do
    return Err("unsupported parser spec version")
  end
  let pattern = required(value, "match")?
  let compiled = compile_match(pattern)?
  let fields = read_array(value, "fields")?
  let (projections, definitions, uses_hash) = compile_fields(fields,
    compiled,
    [],
    [],
    Set.new(),
    false)?
  let runtime_fields = JsonArray(List.map(fields, field_parameter))
  let parameter = encode_json_value(JsonObject([("match", pattern), ("fields", runtime_fields)]))?
  let bindings = [
    "unhex({bind_parser_spec:String}) AS bps_spec",
    json_sql(),
    values_sql(),
    time_sql(),
    text_sql()
  ]
  Ok(CompiledParser {
    with_sql: "WITH\n" <> String.join(bindings, ",\n"),
    from_sql: project_stages(compiled, definitions),
    matched_sql: "bps_matched",
    fields: projections,
    spec_hex: Bytes.to_hex(Bytes.from_utf8(parameter)),
    uses_hash: uses_hash
  })
end
