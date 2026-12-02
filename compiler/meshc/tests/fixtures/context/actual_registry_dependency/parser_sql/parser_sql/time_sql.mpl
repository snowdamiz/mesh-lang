pub fn time_sql() -> String do
  """
  ['Jan','Feb','Mar','Apr','May','Jun','Jul','Aug','Sep','Oct','Nov','Dec'] AS bps_months,
  (bps_arg0 -> arrayMap(y -> y % 4 = 0 AND (y % 100 != 0 OR y % 400 = 0), [bps_arg0])[1]) AS bps_leap,
  ((bps_arg0,bps_arg1,bps_arg2) -> arrayMap((y,m,d) -> 365*(y-1) + intDiv(y-1,4) - intDiv(y-1,100) + intDiv(y-1,400)
      + [0,31,59,90,120,151,181,212,243,273,304,334][m] + (m > 2 AND bps_leap(y)) + d - 719163, [bps_arg0],[bps_arg1],[bps_arg2])[1]) AS bps_epoch_days,
  (bps_arg0 -> arrayMap(z -> if(startsWith(z,'-'), -1, 1) *
      (toInt64OrZero(substring(z,2,2))*60 + toInt64OrZero(right(z,2))), [bps_arg0])[1]) AS bps_zone_minutes,
  (bps_arg0 -> arrayMap(z -> z IN ('Z','z','UTC','GMT','UT') OR (toInt64OrZero(substring(z,2,2)) <= 23 AND toInt64OrZero(right(z,2)) <= 59), [bps_arg0])[1]) AS bps_zone_valid,
  ((bps_arg0,bps_arg1,bps_arg2,bps_arg3,bps_arg4,bps_arg5) -> arrayMap((y,m,d,time_,fraction_,zone_) -> if(
      y >= 1 AND m BETWEEN 1 AND 12 AND d BETWEEN 1 AND ([31,28,31,30,31,30,31,31,30,31,30,31][m] + (m = 2 AND bps_leap(y)))
        AND toInt64OrZero(substring(time_,1,2)) <= 23 AND toInt64OrZero(substring(time_,4,2)) <= 59
        AND toInt64OrZero(substring(time_,7,2)) <= 59 AND bps_zone_valid(zone_),
      (bps_epoch_days(y,m,d)*86400 + toInt64OrZero(substring(time_,1,2))*3600 + toInt64OrZero(substring(time_,4,2))*60
        + toInt64OrZero(substring(time_,7,2)) - bps_zone_minutes(zone_)*60)*1000 + toInt64OrZero(rightPad(left(fraction_,3),3,'0')),
      CAST(NULL,'Nullable(Int64)')), [bps_arg0],[bps_arg1],[bps_arg2],[bps_arg3],[bps_arg4],[bps_arg5])[1]) AS bps_epoch,
  (bps_arg0 -> arrayMap(g -> bps_epoch(toInt64OrZero(g[1]),toInt64OrZero(g[2]),toInt64OrZero(g[3]),g[4],g[5],g[6]), [bps_arg0])[1]) AS bps_iso_parts,
  (s -> bps_iso_parts(extractGroups(s, '\\\\A([0-9]{4})-([0-9]{2})-([0-9]{2})[Tt ]([0-9]{2}:[0-9]{2}:[0-9]{2})(?:[.]([0-9]+))?([Zz]|[+-][0-9]{2}:?[0-9]{2})\\\\z'))) AS bps_iso,
  (bps_arg0 -> arrayMap(g -> bps_epoch(toInt64OrZero(g[3]),indexOf(bps_months,g[2]),toInt64OrZero(g[1]),g[4],'',g[5]), [bps_arg0])[1]) AS bps_legacy_parts,
  (bps_arg0 -> arrayMap(s -> if(startsWith(s,'[') AND endsWith(s,']'),substring(s,2,greatest(0,toInt64(length(s))-2)),s), [bps_arg0])[1]) AS bps_unbracket,
  (s -> bps_legacy_parts(extractGroups(bps_unbracket(s), '\\\\A([0-9]{1,2})/([A-Za-z]{3})/([0-9]{4}):([0-9]{2}:[0-9]{2}:[0-9]{2}) ([+-][0-9]{4})\\\\z'))) AS bps_apache,
  ((bps_arg0,bps_arg1) -> arrayMap((g,y) -> bps_epoch(y,indexOf(bps_months,g[1]),toInt64OrZero(g[2]),g[3],'','Z'), [bps_arg0],[bps_arg1])[1]) AS bps_syslog_parts,
  ((s,y) -> bps_syslog_parts(extractGroups(s, '\\\\A([A-Za-z]{3}) +([0-9]{1,2}) ([0-9]{2}:[0-9]{2}:[0-9]{2})\\\\z'),y)) AS bps_syslog,
  (s -> bps_legacy_parts(extractGroups(s, '\\\\A(?:(?:Mon|Tue|Wed|Thu|Fri|Sat|Sun), +)?([0-9]{1,2}) +([A-Za-z]{3}) +([0-9]{4}) +([0-9]{2}:[0-9]{2}:[0-9]{2}) +([+-][0-9]{4}|UT|UTC|GMT|Z)\\\\z'))) AS bps_rfc2822,
  ((bps_arg0,bps_arg1,bps_arg2) -> arrayMap((s,format_,y) -> multiIf(
      format_ IN ('iso8601','rfc3339'), bps_iso(s),
      format_ = 'rfc2822', bps_rfc2822(s),
      format_ = 'syslog', coalesce(bps_iso(s),bps_syslog(s,y)),
      format_ = 'apache', bps_apache(s),
      coalesce(bps_iso(s),bps_syslog(s,y),bps_apache(s))), [bps_arg0],[bps_arg1],[bps_arg2])[1]) AS bps_calendar,
  (bps_arg0 -> arrayMap(s -> if(bps_is_float(s),
      bps_decimal_int(bps_decimal_parts(s),3,true),bps_error('type_mismatch')), [bps_arg0])[1]) AS bps_unix_decimal,
  (bps_arg0 -> arrayMap(v -> multiIf(
      v.1 = 'float', bps_unix_decimal(toString(reinterpretAsFloat64(v.2))),
      v.1 IN ('text','string','number','int'), bps_unix_decimal(v.2),
      bps_error('type_mismatch')), [bps_arg0])[1]) AS bps_unix_seconds,
  ((bps_arg0,bps_arg1) -> arrayMap((v,divisor) -> if(v.1 = 'int',
      bps_value('int',toString(intDiv(toInt64OrZero(v.2),divisor))),v), [bps_arg0],[bps_arg1])[1]) AS bps_div_time,
  (v -> if(v.1 = 'int',bps_value('timestamp',v.2),bps_error('invalid_time'))) AS bps_unix_timestamp,
  ((bps_arg0,bps_arg1,bps_arg2) -> arrayMap((v,format_,y) -> if(bps_is_text(v),
      bps_optional('timestamp',toString(bps_calendar(v.2,format_,y)),'invalid_time'),
      bps_error('type_mismatch')), [bps_arg0],[bps_arg1],[bps_arg2])[1]) AS bps_parse_time,
  ((bps_arg0,bps_arg1,bps_arg2) -> arrayMap((v,format_,y) -> if(v.1 IN ('json','number'),
      bps_error('invalid_time'),bps_parse_time(v,format_,y)), [bps_arg0],[bps_arg1],[bps_arg2])[1]) AS bps_parse_time_explicit,
  ((bps_arg0,bps_arg1,bps_arg2) -> arrayMap((v,year_,text_match) -> multiIf(
      v.1 = 'timestamp', v,
      v.1 IN ('number','int'), bps_optional('timestamp',toString(toInt64OrNull(bps_to_int(v,false).2)),'invalid_time'),
      v.1 = 'text' OR (text_match AND v.1 = 'string'), bps_parse_time(v,'auto',year_),
      bps_error('type_mismatch')), [bps_arg0],[bps_arg1],[bps_arg2])[1]) AS bps_to_time
  """
end
