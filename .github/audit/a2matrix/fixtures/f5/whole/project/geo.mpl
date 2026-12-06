pub struct Point do
  x :: Int
  y :: Int
end

pub type Shape do
  Dot
  Line(Int)
end

pub type Distance = Int
pub fn origin() -> Int = 0
fn local_number() -> Int = 99
