import Matcher
from Matcher import Step, Value, Fields

test("uses literal, integer, finite float, then word at equal specificity") do
  let trie = Matcher.empty_trie()
    |> Matcher.add_template(1, [Step.Literal("result"), Step.CaptureWord])
    |> Matcher.add_template(2, [Step.Literal("result"), Step.CaptureFloat])
    |> Matcher.add_template(3, [Step.Literal("result"), Step.CaptureInt])
    |> Matcher.add_template(4, [Step.Literal("result"), Step.Literal("retry")])
  let outcomes = for body in [
    "result=+42",
    "result=-3.5",
    "result café",
    "result=retry",
    "result=NaN",
    "result=1e999"
  ] do
    case Matcher.match_body(trie, body) do
      Some(hit) -> hit.winner.template_id
      None -> 0
    end
  end
  assert_eq(outcomes, [3, 2, 1, 4, 1, 1])
  case Matcher.match_body(trie, "result=+42") do
    Some(hit) ->
      case hit.fields do
        Fields.Field(Value.Whole(number), Fields.NoFields) -> assert_eq(number, 42)
        _ -> assert(false)
      end
    None -> assert(false)
  end
end

test("counts literals across competing paths and resolves identical templates by ID") do
  let trie = Matcher.empty_trie()
    |> Matcher.add_template(4, [Step.Literal("first"), Step.CaptureWord, Step.CaptureWord])
    |> Matcher.add_template(8, [Step.CaptureWord, Step.Literal("second"), Step.Literal("third")])
    |> Matcher.add_template(7, [Step.CaptureWord, Step.Literal("second"), Step.Literal("third")])
    |> Matcher.add_template(9, [Step.CaptureWord, Step.Literal("second"), Step.Literal("third")])
  case Matcher.match_body(trie, "first second third") do
    Some(hit) -> assert_eq(hit.winner.template_id, 7)
    None -> assert(false)
  end
end

test("binds original until text at the first matching suffix and limits each hole") do
  let trie = Matcher.empty_trie()
    |> Matcher.add_template(1,
      [Step.Literal("msg"), Step.CaptureUntil, Step.Literal("status"), Step.CaptureInt])
  case Matcher.match_body(trie, "msg= café,  status pending status=204\r") do
    Some(hit) ->
      case hit.fields do
        Fields.Field(Value.Text(message), Fields.Field(Value.Whole(status), Fields.NoFields)) ->
          assert_eq(message, "café,  status pending")
          assert_eq(status, 204)
        _ -> assert(false)
      end
    None -> assert(false)
  end
  for body in [
    "msg status 1",
    "msg a b c d e f g h i status 1",
    "msg broken status no",
    "msg ok status 1 extra"
  ] do
    case Matcher.match_body(trie, body) do
      None -> assert(true)
      Some(_) -> assert(false)
    end
  end
  case Matcher.match_body(trie, "msg a b c d e f g h status 1") do
    Some(_) -> assert(true)
    None -> assert(false)
  end
end

test("selection predicates preserve ties and compare the full Int domain") do
  assert(Matcher.lower_id_wins(-9223372036854775807 - 1, 9223372036854775807))
  assert(!Matcher.lower_id_wins(9223372036854775807, -9223372036854775807 - 1))
  assert(!Matcher.lower_id_wins(7, 7))
  assert(Matcher.more_literals_win(0, 1))
  assert(Matcher.more_literals_win(-9223372036854775807 - 1, 9223372036854775807))
  assert(!Matcher.more_literals_win(9223372036854775807, -9223372036854775807 - 1))
  assert(!Matcher.more_literals_win(5, 5))
end
