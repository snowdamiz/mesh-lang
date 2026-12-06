"""Ordinary source-reviewed fixtures from REPL-1 live-5049 and REPL-2 live-7fe."""

APP_MAIN='fn total(a :: Int, b :: Int) -> Int do\n  a + b\nend\n\nfn main() do\n  println("total=#{total(18, 24)}")\nend\n'
MAIN_LANES=[
('simple multiline main then scalar', 'fn main() -> Int do\n  19\nend\n8 + 5\n', ['Defined: main :: () -> Int', '13 :: Int'],{},()),
('direct definition is inert, then helper', 'fn main() do\n  println("lane_two_body")\nend\nfn times(n :: Int) -> Int do\n  n * 5\nend\ntimes(4)\n', ['Defined: main :: () -> ()', 'Defined: times :: (Int) -> Int', '20 :: Int'],{},('lane_two_body',)),
('load main and ordinary helper, nonexecuting', ':load garden.mpl\nbump(7)\n20 - 4\n', ['Loaded \'garden.mpl\'','10 :: Int','16 :: Int'],{'garden.mpl':'fn main() do\n  println("lane_three_body")\nend\nfn bump(n :: Int) -> Int do n + 3 end\n'},('lane_three_body',)),
('call ordinary main explicitly after direct definition', 'fn main() -> Int do\n  23\nend\n6 * 3\nmain()\n7 + 4\n', ['Defined: main :: () -> Int', '18 :: Int', '23 :: Int', '11 :: Int'],{},()),
('primitive and small compound result after main', 'fn main() -> Int do\n  29\nend\n2 < 5\nSome(8)\n9 + 8\n', ['Defined: main :: () -> Int', 'true :: Bool', 'Some(8) :: Option<Int>', '17 :: Int'],{},()),
('load callable main and independent helper', ':load arithmetic.mpl\nraise_by_two(10)\nmain()\n9 * 3\n', ['Loaded \'arithmetic.mpl\'','12 :: Int','31 :: Int','27 :: Int'],{'arithmetic.mpl':'fn raise_by_two(n :: Int) -> Int do n + 2 end\nfn main() -> Int do 31 end\n'},()),
('ordinary definitions before and after main', 'fn plus_one(n :: Int) -> Int do\n  n + 1\nend\nfn main() -> Int do\n  37\nend\nfn plus_four(n :: Int) -> Int do\n  plus_one(n) + 3\nend\nplus_four(8)\nplus_one(4)\n', ['Defined: plus_one :: (Int) -> Int', 'Defined: main :: () -> Int', 'Defined: plus_four :: (Int) -> Int', '12 :: Int', '5 :: Int'],{},()),
('ordinary two-file definition load', ':load first.mpl\nleft(8)\n:load second.mpl\nright(7)\nleft(5)\n', ['Loaded \'first.mpl\'','16 :: Int','Loaded \'second.mpl\'','21 :: Int','10 :: Int'],{'first.mpl':'fn left(n :: Int) -> Int do n * 2 end\n','second.mpl':'fn main() do println("lane_eight_body") end\nfn right(n :: Int) -> Int do n * 3 end\n'},('lane_eight_body',)),
('load no-main file then define main; app O0', ':load basics.mpl\nfn main() -> Int do\n  41\nend\nshift(10)\n', ["Loaded 'basics.mpl'", 'Defined: main :: () -> Int', '15 :: Int'],{'basics.mpl':'fn shift(n :: Int) -> Int do n + 5 end\n'},()),
('ordinary loaded helper + direct main and type query; app O2', 'fn main() -> Int do\n  43\nend\n:load calculate.mpl\n:type answer(4)\nanswer(4)\n', ['Defined: main :: () -> Int', "Loaded 'calculate.mpl'", 'answer(4) :: Int', '28 :: Int'],{'calculate.mpl':'fn answer(n :: Int) -> Int do n * 7 end\n'},()),
]

def inp(*lines): return "\n".join((*lines,":quit"))+"\n"
double="fn double(x :: Int) -> Int do x * 2 end"
box="struct Box do v :: Int end"
word='fn word() -> String do "hello" end'
inter="interface Named do fn name(self) -> String end"
impl='impl Named for Box do fn name(self) -> String do "box" end end'
module="module M do fn one() -> Int do 1 end end"
choice="type Choice do\n  Yes\n  No\nend"
alias="type Count = Int"
d="Defined: double :: (Int) -> Int"
w="Defined: word :: () -> String"
defs={"defs.mpl":"fn triple(n :: Int) -> Int do n * 3 end\n"}
group={"clauses.mpl":'fn classify() -> String do "zero" end\nfn classify(true) = 1\nfn classify(false) = 0\n'}
neighbor=inp(double,"let x = 21","double(x)",":load defs.mpl","triple(4)",":type triple(4)",word,"word()")
neighbor_exp=[d,"Defined: x","42 :: Int","Loaded 'defs.mpl'","12 :: Int","triple(4) :: Int",w,'"hello" :: String']
DISPLAY_LANES=[
 ("stored struct after callable",inp(double,box,"Box { v: double(21) }"),[d,"Defined: Box","Box { v: 42 } :: Box"],{}),
 ("sum and alias after callable",inp(double,choice,alias,word,"word()"),[d,"Defined: Choice","Defined: Count",w,'"hello" :: String'],{}),
 ("module containing function, then following function",inp(double,module,word),[d,"Defined: M",w],{}),
 ("interface and implementation identities",inp(double,box,inter,impl,word),[d,"Defined: Box","Defined: Named","Defined: Named",w],{}),
 ("ordinary binding then nominal definition",inp(double,"let x = 21",box),[d,"Defined: x","Defined: Box"],{}),
 ("load an ordinary callable definition without executing its body",inp(":load defs.mpl",box,"triple(4)"),["Loaded 'defs.mpl'","Defined: Box","12 :: Int"],{"defs.mpl":defs["defs.mpl"]+'fn loud() do println("UNEXPECTED_LOAD_BODY_MARKER") end\n'}),
 ("loaded grouped clauses and same-name arity distinction",inp(":load clauses.mpl","fn classify(true) = 1"),["Loaded 'clauses.mpl'","Defined: classify :: (Bool) -> Int"],group),
 ("ordinary healthy loaded and typed output neighbor",neighbor,neighbor_exp,defs),
 ("multiline typed function plus ordinary nondiverging Boolean expressions and function",inp("fn add(x :: Int, y :: Int) -> Int do","  x + y","end","add(20, 22)","1 < 2","2.5 * 2.0","false and true","true or false","fn both(a :: Bool, b :: Bool) -> Bool do a and b end",box,"both(true, false)","both(true, true)","false || true","true && false"),["Defined: add :: (Int, Int) -> Int","42 :: Int","true :: Bool","5.0 :: Float","false :: Bool","true :: Bool","Defined: both :: (Bool, Bool) -> Bool","Defined: Box","false :: Bool","true :: Bool","true :: Bool","false :: Bool"],{}),
 ("complete declaration sequence",inp(double,box,choice,alias,module,"actor Ping() do 1 end",inter,impl,"let x = 4",word),[d,"Defined: Box","Defined: Choice","Defined: Count","Defined: M","Defined: Ping :: () -> Pid<a>","Defined: Named","Defined: Named","Defined: x",w],{}),
]

# The source-reviewed healthy nondiverging #91 application control (live-7fe).
SHORT_CIRCUIT = '''fn mark(b :: Bool) -> Bool do
  println("effect")
  b
end
fn both(a :: Bool, b :: Bool) -> Bool do a and b end
fn either(a :: Bool, b :: Bool) -> Bool do a || b end
fn main() do
  println("#{false and mark(true)}")
  println("#{true or mark(false)}")
  println("#{true && mark(false)}")
  println("#{false || mark(true)}")
  println("#{both(true, true)} #{both(true, false)}")
  println("#{either(false, true)} #{either(false, false)}")
end
'''
SHORT_CIRCUIT_EXPECTED = "false\ntrue\neffect\nfalse\neffect\ntrue\ntrue false\ntrue false\n"

MAIN_NEIGHBOR = inp(
    "fn scale(n :: Int) -> Int do", "  n * 6", "end",
    "scale(7)", "let offset = 3", "offset + 8", "2 * 9",
)
MAIN_NEIGHBOR_EXPECTED = [
    "Defined: scale :: (Int) -> Int", "42 :: Int", "Defined: offset", "11 :: Int", "18 :: Int",
]
