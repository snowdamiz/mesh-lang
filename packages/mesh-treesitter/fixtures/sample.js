import { area } from "./shapes";
const label = "café";
export function describe(width, height) {
  return format(label, area(width, height), `size ${width}`);
}
