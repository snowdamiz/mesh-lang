## UTF-8 White_Space, matching the scorer and matcher. Comma and equals
## remain literal syntax tokens in Drain rather than gaps.
pub fn whitespace_width(first :: Int, second :: Int, third :: Int) -> Int do
  if first == 32 || (first >= 9 && first <= 13) do
    return 1
  end
  case first do
    194 when second == 133 || second == 160 -> 2
    225 when second == 154 && third == 128 -> 3
    226 when second == 128
      && ((third >= 128 && third <= 138) || third == 168 || third == 169 || third == 175) -> 3
    226 when second == 129 && third == 159 -> 3
    227 when second == 128 && third == 128 -> 3
    _ -> 0
  end
end
