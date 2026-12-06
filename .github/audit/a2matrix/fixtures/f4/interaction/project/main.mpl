from Alpha import later, id, twice_apply
struct Note do
  n :: Int
  word :: String
end
fn main() do
  let record = later(Note { n: 8, word: "eight" })
  let text = later("green")
  let number = later(3)
  let preserved = id(record)
  println("#{preserved().n} #{text()} #{number()} #{record().word}")
  println("#{twice_apply(fn x -> x * 2 end, 3)} #{twice_apply(fn x -> x <> "?" end, "yes")}")
end
