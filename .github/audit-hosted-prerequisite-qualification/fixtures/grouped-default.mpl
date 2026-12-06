struct Cfg do
  n :: Int
end
impl Default for Cfg do
  fn default() -> Cfg = Cfg { n: 7 }
end
fn main() do
  let direct :: Int = default()
  let grouped :: Int = (default)()
  let nested :: Int = ((default))()
  let cfg :: Cfg = (default)()
  println("#{direct} #{grouped} #{nested} #{cfg.n}")
end
