# Inno Setup translations

Setup messages for the two Chinese variants. Inno Setup 6.7 does not install them
with the compiler, so `packaging/cajonera.iss` reads them from here; every other
language comes from the compiler.

They are unmodified copies of `Files/Languages/` in
[jrsoftware/issrc](https://github.com/jrsoftware/issrc) at commit
`c4f8608771f9b4eb3dc8735a42daaad8ba5341eb`, distributed under the Inno Setup License
(`LICENSE.txt`). Each file names its translators. Do not edit them here: replace
them with a newer upstream copy and update the hashes.

| File | SHA-256 |
| --- | --- |
| `ChineseSimplified.isl` | `e0b0b350e2245f3c5e65586dfe43d574f6e7f06f2261149aba284954b3fc9a8d` |
| `ChineseTraditional.isl` | `368a84923b6af835d89ba36e04d1e6a667b2b6afd25f09f243703b337018f6ab` |
