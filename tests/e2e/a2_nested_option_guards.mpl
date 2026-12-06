fn show_inner(o :: Option<Bool>) -> String do
  case o do
    Some(true) -> "Some(true)"
    Some(false) -> "Some(false)"
    None -> "None"
  end
end

fn show_outer(o :: Option<Option<Bool>>) -> String do
  case o do
    Some(inner) -> "Some(" <> show_inner(inner) <> ")"
    None -> "None"
  end
end

fn case_nested_opt(v :: Option<Option<Bool>>, g :: Bool) -> String do
  case v do
    Some(Some(true)) when g -> "arm1-sst-g"
    Some(Some(b)) when b and not g -> "arm2-sst-ng"
    Some(Some(b)) when g -> "arm3-ssb-g-#{b}"
    Some(Some(b)) -> "arm4-ssb-#{b}"
    Some(None) when g -> "arm5-sn-g"
    Some(None) -> "arm6-sn"
    None when g -> "arm7-n-g"
    None -> "arm8-n"
  end
end

fn match_nested_opt(v :: Option<Option<Bool>>, g :: Bool) -> String do
  match v do
    Some(Some(true)) when g -> "arm1-sst-g"
    Some(Some(b)) when b and not g -> "arm2-sst-ng"
    Some(Some(b)) when g -> "arm3-ssb-g-#{b}"
    Some(Some(b)) -> "arm4-ssb-#{b}"
    Some(None) when g -> "arm5-sn-g"
    Some(None) -> "arm6-sn"
    None when g -> "arm7-n-g"
    None -> "arm8-n"
  end
end

fn renamed_nested_opt(val_in :: Option<Option<Bool>>, flag_in :: Bool) -> String do
  case val_in do
    Option.Some(Option.Some(true)) when flag_in -> "arm1-sst-g"
    Option.Some(Option.Some(bit)) when bit and not flag_in -> "arm2-sst-ng"
    Option.Some(Option.Some(bit)) when flag_in -> "arm3-ssb-g-#{bit}"
    Option.Some(Option.Some(bit)) -> "arm4-ssb-#{bit}"
    Option.Some(Option.None) when flag_in -> "arm5-sn-g"
    Option.Some(Option.None) -> "arm6-sn"
    Option.None when flag_in -> "arm7-n-g"
    Option.None -> "arm8-n"
  end
end

fn clause_nested_opt(Some(Some(true)), g) -> String when g = "arm1-sst-g"
fn clause_nested_opt(Some(Some(b)), g) when b and not g = "arm2-sst-ng"
fn clause_nested_opt(Some(Some(b)), g) when g = "arm3-ssb-g-#{b}"
fn clause_nested_opt(Some(Some(b)), _) = "arm4-ssb-#{b}"
fn clause_nested_opt(Some(None), g) when g = "arm5-sn-g"
fn clause_nested_opt(Some(None), _) = "arm6-sn"
fn clause_nested_opt(None, g) when g = "arm7-n-g"
fn clause_nested_opt(None, _) = "arm8-n"

fn fallthrough_to_later(v :: Option<Option<Bool>>, g :: Bool) -> String do
  case v do
    Some(_) when g -> "wide-some-g"
    Some(Some(true)) -> "spec-sst"
    Some(None) -> "spec-sn"
    Some(Some(false)) -> "spec-ssf"
    None -> "none"
  end
end

fn or_and_as_nested(v :: Option<Option<Bool>>, g :: Bool) -> String do
  case v do
    Some(Some(true) as inner) when g -> "as-inner-" <> show_inner(inner)
    (Some(None) | None) as whole when g -> "or-empty-g-" <> show_outer(whole)
    Some(Some(b)) -> "val-#{b}"
    Some(None) -> "sn"
    None -> "n"
  end
end

fn main() do
  let clos = fn Some(Some(true)), g when g -> "arm1-sst-g"
    | Some(Some(b)), g when b and not g -> "arm2-sst-ng"
    | Some(Some(b)), g when g -> "arm3-ssb-g-#{b}"
    | Some(Some(b)), _ -> "arm4-ssb-#{b}"
    | Some(None), g when g -> "arm5-sn-g"
    | Some(None), _ -> "arm6-sn"
    | None, g when g -> "arm7-n-g"
    | None, _ -> "arm8-n"
  end
  println("None|false|case=#{case_nested_opt(None, false)}|match=#{match_nested_opt(None, false)}|ren=#{renamed_nested_opt(None, false)}|clause=#{clause_nested_opt(None, false)}|clos=#{clos(None, false)}|fall=#{fallthrough_to_later(None, false)}|oras=#{or_and_as_nested(None, false)}")
  println("None|true|case=#{case_nested_opt(None, true)}|match=#{match_nested_opt(None, true)}|ren=#{renamed_nested_opt(None, true)}|clause=#{clause_nested_opt(None, true)}|clos=#{clos(None, true)}|fall=#{fallthrough_to_later(None, true)}|oras=#{or_and_as_nested(None, true)}")
  println("Some(None)|false|case=#{case_nested_opt(Some(None), false)}|match=#{match_nested_opt(Some(None), false)}|ren=#{renamed_nested_opt(Some(None), false)}|clause=#{clause_nested_opt(Some(None), false)}|clos=#{clos(Some(None), false)}|fall=#{fallthrough_to_later(Some(None), false)}|oras=#{or_and_as_nested(Some(None), false)}")
  println("Some(None)|true|case=#{case_nested_opt(Some(None), true)}|match=#{match_nested_opt(Some(None), true)}|ren=#{renamed_nested_opt(Some(None), true)}|clause=#{clause_nested_opt(Some(None), true)}|clos=#{clos(Some(None), true)}|fall=#{fallthrough_to_later(Some(None), true)}|oras=#{or_and_as_nested(Some(None), true)}")
  println("Some(Some(false))|false|case=#{case_nested_opt(Some(Some(false)), false)}|match=#{match_nested_opt(Some(Some(false)), false)}|ren=#{renamed_nested_opt(Some(Some(false)), false)}|clause=#{clause_nested_opt(Some(Some(false)), false)}|clos=#{clos(Some(Some(false)), false)}|fall=#{fallthrough_to_later(Some(Some(false)), false)}|oras=#{or_and_as_nested(Some(Some(false)), false)}")
  println("Some(Some(false))|true|case=#{case_nested_opt(Some(Some(false)), true)}|match=#{match_nested_opt(Some(Some(false)), true)}|ren=#{renamed_nested_opt(Some(Some(false)), true)}|clause=#{clause_nested_opt(Some(Some(false)), true)}|clos=#{clos(Some(Some(false)), true)}|fall=#{fallthrough_to_later(Some(Some(false)), true)}|oras=#{or_and_as_nested(Some(Some(false)), true)}")
  println("Some(Some(true))|false|case=#{case_nested_opt(Some(Some(true)), false)}|match=#{match_nested_opt(Some(Some(true)), false)}|ren=#{renamed_nested_opt(Some(Some(true)), false)}|clause=#{clause_nested_opt(Some(Some(true)), false)}|clos=#{clos(Some(Some(true)), false)}|fall=#{fallthrough_to_later(Some(Some(true)), false)}|oras=#{or_and_as_nested(Some(Some(true)), false)}")
  println("Some(Some(true))|true|case=#{case_nested_opt(Some(Some(true)), true)}|match=#{match_nested_opt(Some(Some(true)), true)}|ren=#{renamed_nested_opt(Some(Some(true)), true)}|clause=#{clause_nested_opt(Some(Some(true)), true)}|clos=#{clos(Some(Some(true)), true)}|fall=#{fallthrough_to_later(Some(Some(true)), true)}|oras=#{or_and_as_nested(Some(Some(true)), true)}")
end
