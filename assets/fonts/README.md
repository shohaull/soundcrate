# Bundled fonts

egui's font loader cannot read `.woff2`, and the two families are variable fonts whose default
instances were *not* the weights we want, so they are checked in as static TTFs instanced at the
right weight. `src/ui/theme.rs` registers the files under the families `Satoshi`,
`Satoshi Semibold` and `Commit Mono`.

| File | Source | Instanced at | Family |
|---|---|---|---|
| `Satoshi-Regular.ttf` | Fontshare, via `~/repos/website` | `wght=400` | `Satoshi` |
| `Satoshi-Semibold.ttf` | Fontshare, via `~/repos/website` | `wght=600` | `Satoshi Semibold` |
| `CommitMono-Regular.ttf` | `~/repos/website/src/fonts/commit-mono.woff2` | `wght=400` | `Commit Mono` |

Regenerate with `fonttools`:

```python
from fontTools.ttLib import TTFont
from fontTools.varLib.instancer import instantiateVariableFont

f = TTFont("Satoshi.woff2")
f.flavor = None
inst = instantiateVariableFont(f, {"wght": 400}, inplace=False, updateFontNames=False)
# then rewrite name IDs 1/2/4/6 to the family/subfamily above
inst.save("Satoshi-Regular.ttf")
```

Licences: Satoshi is licensed under the Fontshare Free Font EULA; Commit Mono is under the
SIL Open Font License (see `COMMIT-MONO-LICENSE.txt`).
