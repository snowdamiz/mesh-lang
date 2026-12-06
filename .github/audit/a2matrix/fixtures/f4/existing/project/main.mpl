from Alpha import later

struct Crate do
  n :: Int
  label :: String
end

fn main() do
  let f = later(Crate { n: 4, label: "four" })
  let c = f()
  println("#{c.n} #{c.label}")
end
