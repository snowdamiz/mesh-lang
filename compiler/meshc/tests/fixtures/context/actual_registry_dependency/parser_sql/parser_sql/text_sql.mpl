# The scanner records each capture's source offset and length before decoding.
# The mask has one ASCII byte per source byte through the last inner tag.
pub fn text_sql() -> String do
  """
  (bps_arg0 -> arrayMap(s -> extractGroups(s, '\\\\A("(?:(?:[^"\\\\\\\\]|\\\\\\\\(?s:.)))*"|\\'(?:(?:[^\\'\\\\\\\\]|\\\\\\\\(?s:.)))*\\')')[1], [bps_arg0])[1]) AS bps_quote,
  (bps_arg0 -> arrayMap(s -> concat('"', arrayStringConcat(arrayMap(part -> multiIf(
      part = unhex('5C27'), unhex('27'), part = '"', unhex('5C22'), part),
      extractAll(substring(s,2,greatest(0,toInt64(length(s))-2)), '[^"\\\\\\\\]+|\\\\\\\\(?s:.)|"'))), '"'), [bps_arg0])[1]) AS bps_quote_json,
  (s -> extractGroups(s, '\\\\A([[:xdigit:]]{8}-[[:xdigit:]]{4}-[[:xdigit:]]{4}-[[:xdigit:]]{4}-[[:xdigit:]]{12})')[1]) AS bps_uuid,
  (s -> extractGroups(s, '\\\\A([0-9]{4}-[0-9]{2}-[0-9]{2}[Tt ][0-9]{2}:[0-9]{2}:[0-9]{2}(?:[.][0-9]+)?(?:[Zz]|[+-][0-9]{2}:?[0-9]{2})|[A-Za-z]{3} {1,2}[0-9]{1,2} [0-9]{2}:[0-9]{2}:[0-9]{2}|\\\\[[0-9]{1,2}/[A-Za-z]{3}/[0-9]{4}:[0-9]{2}:[0-9]{2}:[0-9]{2} [+-][0-9]{4}\\\\]|[0-9]{1,2}/[A-Za-z]{3}/[0-9]{4}:[0-9]{2}:[0-9]{2}:[0-9]{2} [+-][0-9]{4})')[1]) AS bps_time_prefix,
  (s -> extractGroups(s, '\\\\A([0-9]{1,3}(?:[.][0-9]{1,3}){3})')[1]) AS bps_v4_prefix,
  (s -> extractGroups(s, '\\\\A([:[:xdigit:].]+)')[1]) AS bps_ip_chars,
  ((bps_arg0,bps_arg1,bps_arg2) -> arrayMap((s,v4,ip) -> if(bps_ipv4(v4) AND NOT match(substring(s,length(v4)+1), '^[.0-9]'),
      v4, if(bps_ipv6(ip),ip,'')), [bps_arg0],[bps_arg1],[bps_arg2])[1]) AS bps_ip_prefix,
  ((bps_arg0,bps_arg1) -> arrayMap((kind,s) -> multiIf(
      kind = 'word', extractGroups(s, '\\\\A([^ \\\\x09-\\\\x0D]+)')[1],
      kind = 'int', extractGroups(s, '\\\\A([+-]?[0-9]+)')[1],
      kind = 'float', extractGroups(s, '\\\\A([+-]?(?:[0-9]+(?:[.][0-9]+)?|[.][0-9]+)(?:[eE][+-]?[0-9]+)?)')[1],
      kind = 'hex', if(match(s,'^0[xX]'),extractGroups(s,'\\\\A(0[xX][[:xdigit:]]+)')[1],extractGroups(s,'\\\\A([[:xdigit:]]+)')[1]),
      kind = 'ip', bps_ip_prefix(s,bps_v4_prefix(s),bps_ip_chars(s)),
      s), [bps_arg0],[bps_arg1])[1]) AS bps_scalar,
  ((bps_arg0,bps_arg1,bps_arg2,bps_arg3) -> arrayMap((kind,s,next_,pos_) -> multiIf(
      kind = 'uuid', bps_uuid(s),
      kind = 'quoted', bps_quote(s),
      kind = 'time', bps_time_prefix(s),
      kind = 'rest', s,
      empty(next_), bps_scalar(kind,s),
      pos_ = 0, '',
      bps_scalar(kind,substring(s,1,greatest(0,toInt64(pos_)-1)))), [bps_arg0],[bps_arg1],[bps_arg2],[bps_arg3])[1]) AS bps_capture,
  ((bps_arg0,bps_arg1,bps_arg2) -> arrayMap((state,kind,capture) -> (
      state.1 + length(capture),
      toUInt8(state.2 AND (kind IN ('until','rest') OR NOT empty(capture))
          AND (kind != 'quoted' OR isValidJSON(bps_quote_json(capture)))
          AND (kind != 'time' OR isNotNull(bps_calendar(capture,'auto',2000)))),
      arrayPushBack(state.3, (if(kind = 'quoted', JSONExtractString(bps_quote_json(capture)),capture),
          state.1, length(capture)))), [bps_arg0],[bps_arg1],[bps_arg2])[1]) AS bps_add_hole,
  ((s,kind,next_) -> if(empty(next_),
      kind != 'word' OR empty(s) OR substring(s,1,1) IN (' ',unhex('09'),unhex('0A'),unhex('0D')),
      startsWith(s,next_))) AS bps_token_fits,
  ((bps_arg0,bps_arg1,bps_arg2,bps_arg3,bps_arg4) -> arrayMap((state,segment,tail,token,pos_) -> multiIf(
      NOT state.2, state,
      segment.1 = 'lit', (state.1 + length(segment.2), toUInt8(startsWith(tail,segment.2)), state.3),
      NOT empty(token) AND segment.1 NOT IN ('until','rest') AND
          bps_token_fits(substring(tail,length(token)+1),segment.1,segment.3),
          (state.1 + length(token),state.2,arrayPushBack(state.3,(token,state.1,length(token)))),
      segment.1 = 'until' AND pos_ = 0, (state.1,0::UInt8,state.3),
      bps_add_hole(state,segment.1,bps_capture(segment.1,tail,segment.3,pos_))), [bps_arg0],[bps_arg1],[bps_arg2],[bps_arg3],[bps_arg4])[1]) AS bps_scan_part,
  ((bps_arg0,bps_arg1,bps_arg2) -> arrayMap((state,segment,tail) -> bps_scan_part(state,segment,tail,bps_token_prefix(tail),position(tail,segment.3)), [bps_arg0],[bps_arg1],[bps_arg2])[1]) AS bps_scan_tail,
  ((line,segments) -> arrayFold((state,segment) -> bps_scan_tail(state,segment,substring(line,state.1)),
      segments,(1::UInt64,toUInt8(length(line)<=65536),CAST([] AS Array(Tuple(String,UInt64,UInt64)))))) AS bps_scan,
  ((gaps,tags) -> arrayStringConcat(arrayMap((gap,tag) -> concat(repeat('0',length(gap)),
      repeat('1',length(tag))), arrayPopBack(gaps),tags))) AS bps_mark_inner_spans,
  (s -> if(length(s) <= 65536 AND match(s,bps_inner_pattern),
      bps_mark_inner_spans(splitByRegexp(bps_inner_pattern,s),extractAll(s,bps_inner_pattern)),'')) AS bps_inner_bytes,
  ((bps_arg0,bps_arg1,bps_arg2) -> arrayMap((capture,marks,quoted_) -> if(
      position(substring(marks,capture.2,capture.3),'1') > 0 OR (quoted_ AND match(capture.1,bps_inner_pattern)),
      bps_inner_marker, bps_value('text',capture.1)), [bps_arg0],[bps_arg1],[bps_arg2])[1]) AS bps_hole_value
  """
end
