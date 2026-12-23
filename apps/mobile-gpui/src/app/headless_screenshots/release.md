# Release notes

A paragraph with **bold**, _italic_, ~~struck~~, `inline code`, and a [link to the docs](https://example.com/docs). It runs long enough to wrap over more than one line on a phone.

## Changes

1. First ordered item
2. Second ordered item with `code`
   - Nested bullet
   - Another nested bullet

- [x] Finished task
- [ ] Open task

> A quote that says something worth keeping, long enough to wrap to a second line.

### A wide table

| Provider | Model | Input tokens | Output tokens |   Cost | Notes                               |
| :------- | :---: | -----------: | ------------: | -----: | ----------------------------------- |
| Claude   | Opus  |    1,204,330 |        88,120 | $12.40 | Longest running session of the week |
| Codex    |  GPT  |      804,100 |        41,022 |  $4.02 | Shared account                      |
| Grok     | Code  |       90,400 |         9,120 |  $0.31 |                                     |

```ts
export function clamp(value: number, min: number, max: number): number {
  return Math.min(Math.max(value, min), max); // a line long enough to scroll sideways
}
```

---

See `src/math.ts:12` for the source.
