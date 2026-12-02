pub fn json_sql() -> String do
  # Render only string tokens through the JSON codec. Escape-token normalization
  # distinguishes an actual escape from a literal backslash followed by 'u'.
  """
  (bps_arg0 -> arrayMap(s -> extractAll(s, '"(?:[^"\\\\\\\\]|\\\\\\\\(?s:.))*"|-?(?:0|[1-9][0-9]*)(?:[.][0-9]+)?(?:[eE][+-]?[0-9]+)?|true|false|null|[^ \\\\t\\\\r\\\\n]'), [bps_arg0])[1]) AS bps_tokens,
  (s -> arrayStringConcat(arrayMap(part -> multiIf(
      part = '\\\\u2028', unhex('e280a8'), part = '\\\\u2029', unhex('e280a9'),
      part = '\\\\/', '/', startsWith(part,'\\\\u'), lower(part), part),
      extractAll(toJSONString(s), '\\\\\\\\u[0-9A-Fa-f]{4}|\\\\\\\\(?s:.)|[^\\\\\\\\]+')))) AS bps_json_quote,
  (t -> arrayStringConcat(arrayMap(x -> if(startsWith(x,'"'),
      bps_json_quote(JSONExtractString(if(startsWith(x,'"'),x,'""'))), x), t))) AS bps_json_text,
  (t -> arrayCumSum(arrayMap(x -> multiIf(x IN ('[','{'), 1, x IN (']','}'), -1, 0), t))) AS bps_depths,
  (bps_arg0 -> arrayMap(t -> arrayMax(bps_depths(t)) <= 128 AND isValidJSON(arrayStringConcat(
      arrayMap(x -> if(match(x, '^-?[0-9]'), '0', x), t), ' ')), [bps_arg0])[1]) AS bps_valid_tokens,
  (t -> arrayExists(x -> startsWith(x,'"') AND match(JSONExtractString(x),bps_inner_pattern), t)) AS bps_json_has_inner,
  ((bps_arg0,bps_arg1) -> arrayMap((s,t) -> multiIf(NOT bps_valid_tokens(t), bps_error('invalid_json'),
      bps_json_has_inner(t), bps_inner_marker, bps_value('json',s)), [bps_arg0],[bps_arg1])[1]) AS bps_cast_json,
  (strings -> length(toJSONString(strings)) - if(getSetting('output_format_json_escape_forward_slashes'),
      arraySum(arrayMap(s -> countSubstrings(s,'/'), strings)), 0)) AS bps_args_strings_size,
  (bps_arg0 -> arrayMap(t -> arrayConcat([1::UInt64], arrayFilter(i -> t[i] = ',',
      arrayFilter((i,d) -> d = 1, arrayEnumerate(t), bps_depths(t))), [length(t)]), [bps_arg0])[1]) AS bps_delimiters,
  ((bps_arg0,bps_arg1) -> arrayMap((t,cuts) -> arrayMap((a,b) -> arraySlice(t,a+1,b-a-1), arrayPopBack(cuts), arrayPopFront(cuts)), [bps_arg0],[bps_arg1])[1]) AS bps_slices,
  (bps_arg0 -> arrayMap(t -> if(length(t) > 2, bps_slices(t,bps_delimiters(t)), CAST([] AS Array(Array(String)))), [bps_arg0])[1]) AS bps_children,
  ((bps_arg0,bps_arg1) -> arrayMap((t,key) -> if(t[1] = '{', arraySlice(arrayLast(child -> JSONExtractString(child[1]) = key, bps_children(t)),3), CAST([] AS Array(String))), [bps_arg0],[bps_arg1])[1]) AS bps_key,
  ((t,path) -> arrayFold((node,key) -> bps_key(node,key), splitByChar('.',path), t)) AS bps_path,
  (bps_arg0 -> arrayMap(t -> multiIf(empty(t) OR t[1] = 'null', bps_value('missing',''),
      bps_json_has_inner(t), bps_inner_marker,
      startsWith(t[1], '"'), bps_value('string', JSONExtractString(t[1])),
      t[1] IN ('true','false'), bps_value('bool',t[1]),
      t[1] IN ('{','['), bps_value('json',arrayStringConcat(t)),
      bps_value('number',t[1])), [bps_arg0])[1]) AS bps_raw_value
  """
end
