struct FloatKey do
  value :: Float
end deriving(Eq, Hash)

fn main() do
  let mi = Map.put(%{1 => 10}, 2, 20)
  let mb = Map.put(%{false => 10}, true, 20)
  let ms = Map.put(%{"a" => 10}, String.trim(" a "), 20)
  println("map neighbors: #{Map.get(mi, 2)} #{Map.get(mb, true)} #{Map.get(ms,
    "a")} #{Map.size(ms)}")
  let si = Set.from_list([1, 2, 1])
  let sb = Set.from_list([false, true, false])
  let ss = Set.from_list(["a", String.trim(" a ")])
  println("set neighbors: #{Set.size(si)} #{Set.size(sb)} #{Set.size(ss)} #{Set.contains(ss, "a")}")
  let tup = Map.put(%{(0.0, 1) => 10}, (-0.0, 1), 20)
  let st = Set.from_list([(0.0, 1), (-0.0, 1)])
  let k = FloatKey { value: 0.0 }
  let alt = FloatKey { value: -0.0 }
  let keymap = Map.put(%{k => 10}, alt, 20)
  let keyset = Set.from_list([k, alt])
  let nan = 0.0 / 0.0
  let kn = FloatKey { value: nan }
  println("tuple: #{Map.size(tup)} #{Map.get(tup, (0.0, 1))} #{Set.size(st)}")
  println("record: #{Map.size(keymap)} #{Map.get(keymap, k)} #{Set.size(keyset)} #{Map.has_key(%{
      kn => 1
    },
    kn)} #{Set.contains(Set.from_list([kn]), kn)}")
end
