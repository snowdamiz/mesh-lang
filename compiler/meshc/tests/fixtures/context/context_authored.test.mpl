from ContextAuthored import Reading, Choice, adjust, choose_for_test

test("compiled authored contextual products and each sum tag") do
  let reading = Reading { amount: 4, ready: true, sample: (9, false) }
  let pair = (7, true)
  let (first, counted, first_pair) = adjust(reading, Waiting, pair)
  assert_eq(first.amount, 5)
  assert_eq(first.ready, true)
  assert_eq(counted, Count(4))
  let (first_n, first_b) = first_pair
  assert_eq(first_n, 7)
  assert_eq(first_b, true)
  let (sample_n, sample_b) = first.sample
  assert_eq(sample_n, 9)
  assert_eq(sample_b, false)
  let (second, flagged, second_pair) = adjust(reading, Count(3), pair)
  assert_eq(second.amount, 7)
  assert_eq(second.ready, true)
  let (second_sample_n, second_sample_b) = second.sample
  assert_eq(second_sample_n, 9)
  assert_eq(second_sample_b, false)
  assert_eq(flagged, Flag(true))
  let (second_n, second_b) = second_pair
  assert_eq(second_n, 4)
  assert_eq(second_b, true)
  let (third, waiting, third_pair) = adjust(reading, Flag(false), pair)
  assert_eq(third.amount, 4)
  assert_eq(third.ready, false)
  let (third_sample_n, third_sample_b) = third.sample
  assert_eq(third_sample_n, 9)
  assert_eq(third_sample_b, false)
  assert_eq(waiting, Waiting)
  let (third_n, third_b) = third_pair
  assert_eq(third_n, 7)
  assert_eq(third_b, true)
end

test("compiled private contextual Bool cases") do
  assert_eq(choose_for_test(true, (-7, false)), Count(-7))
  assert_eq(choose_for_test(false, (-7, false)), Flag(false))
  assert_eq(choose_for_test(true, (9223372036854775807, true)), Count(9223372036854775807))
  assert_eq(choose_for_test(false, (9223372036854775807, true)), Flag(true))
  let minimum = -9223372036854775807 - 1
  assert_eq(choose_for_test(true, (minimum, false)), Count(minimum))
  assert_eq(choose_for_test(false, (minimum, false)), Flag(false))
end
