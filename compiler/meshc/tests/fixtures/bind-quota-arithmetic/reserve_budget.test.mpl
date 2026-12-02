from IngestQuota import reserve_budget

test("actual production arithmetic at boundary") do
  assert_eq(reserve_budget(10, 4, 6), 10)
  assert_eq(reserve_budget(10, 4, 7), -1)
  assert_eq(reserve_budget(9223372036854775807, 9223372036854775807, 1), -1)
  assert_eq(reserve_budget(9223372036854775807, 9223372036854775806, 1), 9223372036854775807)
  assert_eq(reserve_budget(-1, 0, 0), -1)
  assert_eq(reserve_budget(10, 11, 0), -1)
end
