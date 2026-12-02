from ContextPremise import Reading, Choice, eligible, select, eligible_scalar, select_scalar

test("compiled conditional aggregate roots") do
  let reading = Reading { amount: 7 }
  assert_eq(eligible(false, reading, false), false)
  assert_eq(eligible(true, reading, false), false)
  assert_eq(eligible(false, reading, true), false)
  assert_eq(eligible(true, reading, true), true)
  let (neither, a) = select(false, reading, false)
  let (first, b) = select(true, reading, false)
  let (last, c) = select(false, reading, true)
  let (both, d) = select(true, reading, true)
  assert_eq(neither.amount, 7)
  assert_eq(first.amount, 7)
  assert_eq(last.amount, 7)
  assert_eq(both.amount, 7)
  assert_eq(a, Waiting)
  assert_eq(b, Waiting)
  assert_eq(c, Waiting)
  assert_eq(d, Count(7))
  assert_eq(eligible(true, Reading { amount: 0 }, true), true)
  assert_eq(eligible(true, Reading { amount: -1 }, true), false)
  assert_eq(eligible(true, Reading { amount: 9223372036854775807 }, true), true)
  let minimum = -9223372036854775807 - 1
  assert_eq(eligible(true, Reading { amount: minimum }, true), false)
end

test("compiled conditional scalar roots") do
  assert_eq(eligible_scalar(false, 7), false)
  assert_eq(eligible_scalar(true, 7), true)
  assert_eq(eligible_scalar(true, -1), false)
  assert_eq(select_scalar(false, 7), 0)
  assert_eq(select_scalar(true, 7), 7)
end
