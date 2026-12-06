from Geo import origin
fn main() do
  let p :: Point = Point { x: 2, y: 3 }
  let d :: Distance = 4
  let s :: Shape = Line(5)
  println("#{p.x + p.y + d} #{inspect(s)}")
end
