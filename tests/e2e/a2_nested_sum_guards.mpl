type AtomVal do
  Zero
  One(Int)
  Two(first :: Bool, second :: String)
end

type Envelope do
  Blank
  Single(AtomVal)
  Tagged(active :: Bool, inner :: Option<AtomVal>)
end

struct Box<T> do
  item :: T
end

fn apply_box<T, R>(b :: Box<T>, f :: Fun(T) -> R) -> R do
  let Box { item } = b
  f(item)
end

fn show_atom(a :: AtomVal) -> String do
  case a do
    Zero -> "Z"
    One(n) -> "O(#{n})"
    Two(b, s) -> "T(#{b},#{s})"
  end
end

fn eval_case(e :: Envelope, g :: Bool) -> String do
  case e do
    Single(One(n)) when g and n > 0 -> "s-one-pos-g:#{n}"
    Single(One(0)) -> "s-one-zero"
    Single(One(n)) -> "s-one-other:#{n}"
    Single(Two(true, s)) when g -> "s-two-tg:#{s}"
    Single(Two(b, s)) -> "s-two:#{b}:#{s}"
    Single(Zero) | Tagged(false, None) when g -> "zero-or-fnone-g"
    Single(Zero) -> "s-zero"
    Tagged(true, Some(Two(b, s) as av)) when b and g -> "t-two-bg:#{s}:#{show_atom(av)}"
    Tagged(act, Some(One(n))) when act or g -> "t-one-ag:#{act}:#{n}"
    Tagged(act, Some(av)) -> "t-some:#{act}:#{show_atom(av)}"
    Tagged(act, None) -> "t-none:#{act}"
    Blank when g -> "blank-g"
    Blank -> "blank"
  end
end

fn eval_clause(Single(One(n)), g) -> String when g and n > 0 = "s-one-pos-g:#{n}"
fn eval_clause(Single(One(0)), _) = "s-one-zero"
fn eval_clause(Single(One(n)), _) = "s-one-other:#{n}"
fn eval_clause(Single(Two(true, s)), g) when g = "s-two-tg:#{s}"
fn eval_clause(Single(Two(b, s)), _) = "s-two:#{b}:#{s}"
fn eval_clause(Single(Zero), g) when g = "zero-or-fnone-g"
fn eval_clause(Tagged(false, None), g) when g = "zero-or-fnone-g"
fn eval_clause(Single(Zero), _) = "s-zero"
fn eval_clause(Tagged(true, Some(Two(b, s) as av)), g) when b and g = "t-two-bg:#{s}:#{show_atom(av)}"
fn eval_clause(Tagged(act, Some(One(n))), g) when act or g = "t-one-ag:#{act}:#{n}"
fn eval_clause(Tagged(act, Some(av)), _) = "t-some:#{act}:#{show_atom(av)}"
fn eval_clause(Tagged(act, None), _) = "t-none:#{act}"
fn eval_clause(Blank, g) when g = "blank-g"
fn eval_clause(Blank, _) = "blank"

fn main() do
  println("Blank|false|case=#{eval_case(Blank, false)}|clause=#{eval_clause(Blank, false)}|wrap=#{apply_box(Box { item: Blank }, fn x -> eval_case(x, false) end)}")
  println("Blank|true|case=#{eval_case(Blank, true)}|clause=#{eval_clause(Blank, true)}|wrap=#{apply_box(Box { item: Blank }, fn x -> eval_case(x, true) end)}")
  println("Single(Zero)|false|case=#{eval_case(Single(Zero), false)}|clause=#{eval_clause(Single(Zero), false)}|wrap=#{apply_box(Box { item: Single(Zero) }, fn x -> eval_case(x, false) end)}")
  println("Single(Zero)|true|case=#{eval_case(Single(Zero), true)}|clause=#{eval_clause(Single(Zero), true)}|wrap=#{apply_box(Box { item: Single(Zero) }, fn x -> eval_case(x, true) end)}")
  println("Single(One(0))|false|case=#{eval_case(Single(One(0)), false)}|clause=#{eval_clause(Single(One(0)), false)}|wrap=#{apply_box(Box { item: Single(One(0)) }, fn x -> eval_case(x, false) end)}")
  println("Single(One(0))|true|case=#{eval_case(Single(One(0)), true)}|clause=#{eval_clause(Single(One(0)), true)}|wrap=#{apply_box(Box { item: Single(One(0)) }, fn x -> eval_case(x, true) end)}")
  println("Single(One(5))|false|case=#{eval_case(Single(One(5)), false)}|clause=#{eval_clause(Single(One(5)), false)}|wrap=#{apply_box(Box { item: Single(One(5)) }, fn x -> eval_case(x, false) end)}")
  println("Single(One(5))|true|case=#{eval_case(Single(One(5)), true)}|clause=#{eval_clause(Single(One(5)), true)}|wrap=#{apply_box(Box { item: Single(One(5)) }, fn x -> eval_case(x, true) end)}")
  println("Single(Two(false, \"a\"))|false|case=#{eval_case(Single(Two(false, "a")), false)}|clause=#{eval_clause(Single(Two(false, "a")), false)}|wrap=#{apply_box(Box { item: Single(Two(false, "a")) }, fn x -> eval_case(x, false) end)}")
  println("Single(Two(false, \"a\"))|true|case=#{eval_case(Single(Two(false, "a")), true)}|clause=#{eval_clause(Single(Two(false, "a")), true)}|wrap=#{apply_box(Box { item: Single(Two(false, "a")) }, fn x -> eval_case(x, true) end)}")
  println("Single(Two(true, \"b\"))|false|case=#{eval_case(Single(Two(true, "b")), false)}|clause=#{eval_clause(Single(Two(true, "b")), false)}|wrap=#{apply_box(Box { item: Single(Two(true, "b")) }, fn x -> eval_case(x, false) end)}")
  println("Single(Two(true, \"b\"))|true|case=#{eval_case(Single(Two(true, "b")), true)}|clause=#{eval_clause(Single(Two(true, "b")), true)}|wrap=#{apply_box(Box { item: Single(Two(true, "b")) }, fn x -> eval_case(x, true) end)}")
  println("Tagged(false, None)|false|case=#{eval_case(Tagged(false, None), false)}|clause=#{eval_clause(Tagged(false, None), false)}|wrap=#{apply_box(Box { item: Tagged(false, None) }, fn x -> eval_case(x, false) end)}")
  println("Tagged(false, None)|true|case=#{eval_case(Tagged(false, None), true)}|clause=#{eval_clause(Tagged(false, None), true)}|wrap=#{apply_box(Box { item: Tagged(false, None) }, fn x -> eval_case(x, true) end)}")
  println("Tagged(true, None)|false|case=#{eval_case(Tagged(true, None), false)}|clause=#{eval_clause(Tagged(true, None), false)}|wrap=#{apply_box(Box { item: Tagged(true, None) }, fn x -> eval_case(x, false) end)}")
  println("Tagged(true, None)|true|case=#{eval_case(Tagged(true, None), true)}|clause=#{eval_clause(Tagged(true, None), true)}|wrap=#{apply_box(Box { item: Tagged(true, None) }, fn x -> eval_case(x, true) end)}")
  println("Tagged(false, Some(Zero))|false|case=#{eval_case(Tagged(false, Some(Zero)), false)}|clause=#{eval_clause(Tagged(false, Some(Zero)), false)}|wrap=#{apply_box(Box { item: Tagged(false, Some(Zero)) }, fn x -> eval_case(x, false) end)}")
  println("Tagged(false, Some(Zero))|true|case=#{eval_case(Tagged(false, Some(Zero)), true)}|clause=#{eval_clause(Tagged(false, Some(Zero)), true)}|wrap=#{apply_box(Box { item: Tagged(false, Some(Zero)) }, fn x -> eval_case(x, true) end)}")
  println("Tagged(true, Some(Zero))|false|case=#{eval_case(Tagged(true, Some(Zero)), false)}|clause=#{eval_clause(Tagged(true, Some(Zero)), false)}|wrap=#{apply_box(Box { item: Tagged(true, Some(Zero)) }, fn x -> eval_case(x, false) end)}")
  println("Tagged(true, Some(Zero))|true|case=#{eval_case(Tagged(true, Some(Zero)), true)}|clause=#{eval_clause(Tagged(true, Some(Zero)), true)}|wrap=#{apply_box(Box { item: Tagged(true, Some(Zero)) }, fn x -> eval_case(x, true) end)}")
  println("Tagged(false, Some(One(0)))|false|case=#{eval_case(Tagged(false, Some(One(0))), false)}|clause=#{eval_clause(Tagged(false, Some(One(0))), false)}|wrap=#{apply_box(Box { item: Tagged(false, Some(One(0))) }, fn x -> eval_case(x, false) end)}")
  println("Tagged(false, Some(One(0)))|true|case=#{eval_case(Tagged(false, Some(One(0))), true)}|clause=#{eval_clause(Tagged(false, Some(One(0))), true)}|wrap=#{apply_box(Box { item: Tagged(false, Some(One(0))) }, fn x -> eval_case(x, true) end)}")
  println("Tagged(true, Some(One(5)))|false|case=#{eval_case(Tagged(true, Some(One(5))), false)}|clause=#{eval_clause(Tagged(true, Some(One(5))), false)}|wrap=#{apply_box(Box { item: Tagged(true, Some(One(5))) }, fn x -> eval_case(x, false) end)}")
  println("Tagged(true, Some(One(5)))|true|case=#{eval_case(Tagged(true, Some(One(5))), true)}|clause=#{eval_clause(Tagged(true, Some(One(5))), true)}|wrap=#{apply_box(Box { item: Tagged(true, Some(One(5))) }, fn x -> eval_case(x, true) end)}")
  println("Tagged(false, Some(Two(false, \"a\")))|false|case=#{eval_case(Tagged(false, Some(Two(false, "a"))), false)}|clause=#{eval_clause(Tagged(false, Some(Two(false, "a"))), false)}|wrap=#{apply_box(Box { item: Tagged(false, Some(Two(false, "a"))) }, fn x -> eval_case(x, false) end)}")
  println("Tagged(false, Some(Two(false, \"a\")))|true|case=#{eval_case(Tagged(false, Some(Two(false, "a"))), true)}|clause=#{eval_clause(Tagged(false, Some(Two(false, "a"))), true)}|wrap=#{apply_box(Box { item: Tagged(false, Some(Two(false, "a"))) }, fn x -> eval_case(x, true) end)}")
  println("Tagged(true, Some(Two(true, \"b\")))|false|case=#{eval_case(Tagged(true, Some(Two(true, "b"))), false)}|clause=#{eval_clause(Tagged(true, Some(Two(true, "b"))), false)}|wrap=#{apply_box(Box { item: Tagged(true, Some(Two(true, "b"))) }, fn x -> eval_case(x, false) end)}")
  println("Tagged(true, Some(Two(true, \"b\")))|true|case=#{eval_case(Tagged(true, Some(Two(true, "b"))), true)}|clause=#{eval_clause(Tagged(true, Some(Two(true, "b"))), true)}|wrap=#{apply_box(Box { item: Tagged(true, Some(Two(true, "b"))) }, fn x -> eval_case(x, true) end)}")
end
