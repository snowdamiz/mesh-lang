from ContextNested import Selection, choose_reading

test("compiled nested contextual Bool cases") do
  assert_eq(choose_reading(false, 7, false), Neither(7))
  assert_eq(choose_reading(true, 7, false), FirstOnly(7))
  assert_eq(choose_reading(false, 7, true), LastOnly(7))
  assert_eq(choose_reading(true, 7, true), Both(7))
end
