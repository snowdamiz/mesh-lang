import { normalize } from "./names";
interface Item { title: string }
const prefix: string = "é";
export function describe(item: Item): string {
  return normalize(`${prefix}: ${item.title}`);
}
