from Billing.Policy import (
  invoice,
  rebate,
)
from Support.Policy import escalate

fn main() do
  println("#{invoice()} #{rebate()} #{escalate()}")
end
