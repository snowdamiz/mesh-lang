from Reading import Reading, SampleState, Label, reading

test("equal readings and distinct readings") do
  let first = reading(12, 1)
  let second = reading(12, 1)
  let third = reading(12, 2)
  assert(first == second)
  assert(first != third)
  assert_eq(first, second)
  assert_ne(first, third)
end

test("state equality uses the payload and variant") do
  let first = Recorded(reading(18, 1))
  let second = Recorded(reading(18, 1))
  let third = Recorded(reading(19, 1))
  assert_eq(first, second)
  assert_ne(first, third)
  assert_ne(first, Waiting)
  assert_eq(Waiting, Waiting)
end

test("rendered comparisons still work") do
  assert_eq(10, 6 + 4)
  assert_ne(3, 4)
  assert_eq("ready", "ready")
  assert_eq([1, 2], [1, 2])
  assert_eq(Label { name: "ready" }, Label { name: "ready" })
  assert_ne(Label { name: "ready" }, Label { name: "waiting" })
end
