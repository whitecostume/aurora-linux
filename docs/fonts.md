# Bundled design fonts

The image ships the same faces the design delivery pins:

| Family | Source | Version | Conversion |
|---|---|---|---|
| Inter | `InterVariable.woff2` | 4.001 | WOFF2 → TTF at image build |
| Noto Sans SC | `NotoSansSC-VF.ttf` | 2.004 | copied as-is |
| JetBrains Mono | `JetBrainsMono-Regular.woff2`, `JetBrainsMono-Bold.woff2` | 2.305 | WOFF2 → TTF at image build |

The sources are the files from the design repository's
`aurora-studio/fonts/`, vendored here because a release build must not depend on
that checkout. They are distributed under the SIL Open Font License 1.1; the
license texts are the [`OFL-*.txt` files](../resources/assets/fonts/) next to the font sources.

`scripts/install-assets.sh --only fonts` converts the WOFF2 sources with
`woff2_decompress` and installs the resulting TTFs under
`/usr/share/fonts/aurora/`. `aurora-text` loads those paths explicitly, so a
distro package cannot replace them by accident.

SHA-256:

```text
693b77d4f32ee9b8bfc995589b5fad5e99adf2832738661f5402f9978429a8e3  InterVariable.woff2
08863c7964612257a90bd821e3127dc5ccb0b5046f881673a1ade5809eb21d0f  JetBrainsMono-Bold.woff2
f1a7a03672cdd494ce0d5543fac6e4360fe22403c6de297fdc2e55a815f7baff  JetBrainsMono-Regular.woff2
d68bafcb48a2707749396aa12bbbd833cb70401f3a9a689fd2902c7e0d295964  NotoSansSC-VF.ttf
```
