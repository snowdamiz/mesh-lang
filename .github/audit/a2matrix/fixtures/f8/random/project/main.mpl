fn main() do
  let lowest = -9223372036854775807 - 1
  let highest = 9223372036854775807
  let s42 = Random.seed(42)
  let s0 = Random.seed(0)
  let sneg = Random.seed(-1)
  println("seed42=#{s42} seed0=#{s0} seedneg=#{sneg}")

  let (s1, v1) = Random.next_int(s42, 1, 100)
  let (s1b, v1b) = Random.next_int(s42, 1, 100)
  println("step1=#{s1} #{v1} same=#{s1 == s1b && v1 == v1b}")

  let (s2, v_single) = Random.next_int(s1, 5, 5)
  let (s3, v_neg_single) = Random.next_int(s2, -7, -7)
  println("single=#{s2} #{v_single} neg_single=#{s3} #{v_neg_single}")

  let (s4, v_neg_range) = Random.next_int(s3, -100, -50)
  println("neg_range=#{s4} #{v_neg_range} in_bounds=#{v_neg_range >= -100 && v_neg_range <= -50}")

  let (s5, v_full) = Random.next_int(s42, lowest, highest)
  println("full=#{s5} #{v_full} in_bounds=#{v_full >= lowest && v_full <= highest}")

  let (s0_a, v0_a) = Random.next_int(0, 0, highest)
  let (s0_b, v0_b) = Random.next_int(s0, 0, highest)
  println("zero_raw=#{s0_a} #{v0_a} eq_seeded=#{s0_a == s0_b && v0_a == v0_b}")

  let (p1_s, p1_v) = Random.next_unit_ppm(s42)
  let (p2_s, p2_v) = Random.next_unit_ppm(p1_s)
  let (p3_s, p3_v) = Random.next_unit_ppm(p2_s)
  println("ppm1=#{p1_s} #{p1_v} ok=#{p1_v >= 0 && p1_v < 1000000}")
  println("ppm2=#{p2_s} #{p2_v} ok=#{p2_v >= 0 && p2_v < 1000000}")
  println("ppm3=#{p3_s} #{p3_v} ok=#{p3_v >= 0 && p3_v < 1000000}")
end
