export function computeImeReplacementWrite(previousValue: string, nextValue: string): string {
  const prev = Array.from(previousValue);
  const next = Array.from(nextValue);
  let shared = 0;
  while (shared < prev.length && shared < next.length && prev[shared] === next[shared]) {
    shared += 1;
  }
  return "\x7f".repeat(prev.length - shared) + next.slice(shared).join("");
}
