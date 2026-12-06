from Alpha import later, id, twice_apply

struct Crate do
  n :: Int
  label :: String
end

fn main() do
  let f = later(Crate { n: 4, label: "four" })
  let g = later("later")
  let h = later(7)
  let c = f()
  println("#{c.n} #{c.label} #{g()} #{h()} #{f().n}")
  let f2 = id(f)
  println("#{f2().label}")
  println("#{twice_apply(fn i -> i + 1 end, 40)} #{twice_apply(fn s -> s <> "!" end, "a")}")
end
