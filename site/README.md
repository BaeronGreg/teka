# The site of Teka

`https://baerongreg.github.io/teka/` (English) and `…/teka/uk/` (Ukrainian), made by `build.py` with plain Python, nothing to install:

```powershell
python site/build.py $env:TEMP\teka-site
python -m http.server 8000 --directory $env:TEMP\teka-site
```

- `page.html`, `privacy.html`, `head.html` — the templates; `en.json`, `uk.json` — the texts (change both).
- The privacy page is made from [PRIVACY.md](../PRIVACY.md).
- `img/<language>/<name>-<width>.webp` — the pictures; they show made-up files only.
- The claims come from the documents of the repository. Light and dark follow the system; no trackers, no outside files.
