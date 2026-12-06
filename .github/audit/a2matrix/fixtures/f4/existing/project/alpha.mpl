pub fn later<T>(x :: T) -> Fun() -> T do
  fn () -> x end
end
