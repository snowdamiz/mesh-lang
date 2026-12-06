pub fn later<T>(x :: T) -> Fun() -> T do
  fn () -> x end
end

pub fn id<T>(x :: T) -> T = x
pub fn twice_apply(f, x) = f(f(x))
