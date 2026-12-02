from Continuation import choose

test("compiled continuations preserve return paths, guard order and lexical binding") do
  assert_eq(choose(5, true, true), 17)
  assert_eq(choose(5, false, true), 5)
  assert_eq(choose(0, true, false), 20)
  assert_eq(choose(0, false, false), 30)
  assert_eq(choose(5, false, false), 45)
  assert_eq(choose(5, true, false), 105)
  assert_eq(choose(-5, false, false), 95)
end
