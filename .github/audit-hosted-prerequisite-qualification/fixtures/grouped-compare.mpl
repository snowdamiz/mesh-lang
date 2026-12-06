fn main() do
  let one = compare([1, 2], [1, 3])
  let two = (compare)([1, 2], [1, 3])
  let three = ((compare))((1, 3), (1, 2))
  let four = (compare)([1, 2], [1, 2])
  println("#{one} #{two} #{three} #{four}")
end
