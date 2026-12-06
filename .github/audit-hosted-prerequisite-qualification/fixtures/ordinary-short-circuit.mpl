fn observe(name :: String, b :: Bool) -> Bool do
  println(name)
  b
end
fn main() do
  let a = false and observe("skip-and", true)
  let b = true or observe("skip-or", false)
  let c = true and observe("taken-and", true)
  let d = false or observe("taken-or", false)
  println("#{a} #{b} #{c} #{d}")
end
