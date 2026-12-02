from IngestQuota import round_up

test("actual production arithmetic at boundary") do
  assert_eq(round_up(1, 1000), 1)
  assert_eq(round_up(1000, 1000), 1)
  assert_eq(round_up(1001, 1000), 2)
  assert_eq(round_up(0, 0), 0)
  assert_eq(round_up(-1, 1), 0)
  assert_eq(round_up(9223372036854775807, 1000000000), 9223372037)
  assert_eq(round_up(1, -1), 0)
end
