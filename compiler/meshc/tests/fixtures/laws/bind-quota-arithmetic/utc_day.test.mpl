from IngestQuota import utc_day

test("quota UTC day uses signed truncation toward zero") do
  assert_eq(utc_day(-86400001), -1)
  assert_eq(utc_day(-86399999), 0)
  assert_eq(utc_day(0), 0)
  assert_eq(utc_day(86400001), 1)
  assert_eq(utc_day(9223372036854775807), 106751991167)
  assert_eq(utc_day(0 - 9223372036854775807 - 1), -106751991167)
end
