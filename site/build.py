"""python site/build.py <folder> — makes the site of Teka: English in <folder>, Ukrainian in <folder>/uk. Nothing to install.

page.html, privacy.html and head.html are the templates, en.json and uk.json the texts; the privacy page is made from
PRIVACY.md, so it always says the same. A picture: {{pic <name> <width on the page> <key of its description>}};
a film: {{film <name> <width> <height> <key of its description>}}."""
import glob, html, json, math, os, random, re, shutil, sys

HERE = os.path.dirname(os.path.abspath(__file__))
SITE = 'https://baerongreg.github.io/teka/'
REPO = 'https://github.com/BaeronGreg/teka'
# name, the round sample, the band, the text on it
THEMES = [('sakura', 'Sakura', '#a8548a', '#5d2f52', '#fff3fa'), ('neon', 'Neon', '#1d6f8f', '#14103a', '#e6f7ff'), ('sunset', 'Sunset', '#b0643c', '#5e3440', '#fff0e6'),
          ('lilac', 'Lilac', '#6a4a96', '#2b2140', '#f1eaff'), ('sakura-oled', 'Sakura OLED', '#000', '#0b0508', '#ffe6f1'), ('mint', 'Mint', '#8fd6b8', '#d3efe1', '#0f3527'), ('lavender', 'Lavender', '#aab4ee', '#dcdff3', '#1d2350')]


def read(name):
    with open(os.path.join(HERE, name), encoding='utf-8') as f:
        return f.read()


def scene(p):
    """The mountains. `p` goes before the ids: the drawing stands on the page twice."""
    rnd, w, h = random.Random(7), 1600, 1000
    a, z = -1200, 2800  # drawn far beyond the 1600 in the middle: on a wide screen the mountains go on instead of growing

    def ridge(base, amp, seed, sharp=0):
        r = random.Random(seed)
        ph = [r.random() * 6.28 for _ in range(5)]

        def f(x):
            t = x / w * 6.28
            v = math.sin(t * 1.1 + ph[0]) * .55 + math.sin(t * 2.3 + ph[1]) * .3 + math.sin(t * 4.1 + ph[2]) * .13
            if sharp:
                v = v * .45 + (.6 - abs(math.sin(t * 1.7 + ph[3]))) * sharp * 1.9 + (.5 - abs(math.sin(t * 4.3 + ph[4]))) * sharp * .22
            return base - amp * v
        return f

    stop = lambda at, name: f'<stop offset="{at}" style="stop-color:var(--{name})"/>'
    grad = lambda i, stops: f'<linearGradient id="{p}{i}" x1="0" y1="0" x2="0" y2="1">{stops}</linearGradient>'
    o = ['<svg class="scene" viewBox="-1200 0 4000 1000" preserveAspectRatio="xMidYMax slice" aria-hidden="true"><defs>', grad('sky', stop(0, 's1') + stop(.38, 's2') + stop(.62, 's3'))]
    o += [grad(f'h{i}', stop(0, f'h{i}') + stop(.7, f'm{i}')) for i in range(5)]
    stars = [(rnd.randint(a, z), rnd.randint(0, 430)) for _ in range(480)]
    o.append(f'</defs><rect x="{a}" width="{z - a}" height="{h}" fill="url(#{p}sky)"/><g class="stars">' + ''.join(f'<circle cx="{x}" cy="{y}" r="{rnd.choice([.8, 1, 1.4])}"/>' for x, y in stars if not 170 < x < 1430) + '</g>')
    ridges = [(ridge(560, 62, 3, .9), 8), (ridge(620, 55, 11, .5), 8), (ridge(690, 55, 5), 16), (ridge(770, 55, 21), 16), (ridge(860, 45, 8), 16)]
    for i, (f, step) in enumerate(ridges):
        o.append(f'<path d="M{a} {h}' + ''.join(f'L{x} {f(x):.1f}' for x in range(a, z + 1, step)) + f'L{z} {h}Z" fill="url(#{p}h{i})"/>')
        if i > 2:
            trees = ''
            for _ in range(175 if i == 3 else 115):
                x, t = rnd.randint(a, z), rnd.randint(16, 30) if i == 3 else rnd.randint(38, 74)
                b = t * .36
                trees += f'M{x} {f(x) + 4 - t:.0f}l{b * .6:.0f} {t * .42:.0f}h{-b * .25:.0f}l{b * .65:.0f} {t * .58:.0f}h{-b * 2:.0f}l{b * .65:.0f} {-t * .58:.0f}h{-b * .25:.0f}z'
            o.append(f'<path d="{trees}" style="fill:var(--h{i})"/>')
    return ''.join(o) + '</svg>'


def orb():
    rnd = random.Random(3)
    return ('<svg class="orb" viewBox="0 0 440 260" aria-hidden="true"><g class="stars">' + ''.join(f'<circle cx="{rnd.randint(4, 436)}" cy="{rnd.randint(4, 256)}" r="{rnd.choice([.8, 1, 1.4])}"/>' for _ in range(26))
            + '</g><circle class="sun" cx="235" cy="128" r="76"/>' + ''.join(f'<rect class="cl" x="{x}" y="{y}" width="{w}" height="8" rx="4"/>' for x, y, w in [(60, 62, 150), (110, 80, 230), (200, 176, 220), (150, 193, 130)]) + '</svg>')


def size(path):
    """Width and height of a webp file with transparent corners or without them."""
    with open(path, 'rb') as f:
        b = f.read(30)
    if b[12:16] == b'VP8X':
        return int.from_bytes(b[24:27], 'little') + 1, int.from_bytes(b[27:30], 'little') + 1
    if b[12:16] == b'VP8 ':
        return int.from_bytes(b[26:28], 'little') & 0x3fff, int.from_bytes(b[28:30], 'little') & 0x3fff
    raise ValueError(path)


class Page:
    def __init__(self, t, root, here, there, en_here, title, desc):
        self.root, self.lang = root, t['lang']
        self.t = dict(t, root=root, here=here, there=there, enHere=en_here, site=SITE, repo=REPO, pageTitle=title, pageDesc=desc, latest=REPO + '/releases/latest', exe=REPO + '/releases/latest/download/Teka.exe',
                      setupExe=REPO + '/releases/latest/download/TekaSetup.exe', issue=REPO + '/issues/new/choose', privacy=root + t['home'] + 'privacy/')

    def files(self, name):
        f = sorted(glob.glob(f'{HERE}/img/{self.lang}/{name}-[0-9]*.webp'), key=lambda p: size(p)[0])
        if not f:
            raise SystemExit(f'no picture {self.lang}/{name}')
        return f

    def srcset(self, name):
        return ', '.join(f'{self.root}img/{self.lang}/{os.path.basename(p)} {size(p)[0]}w' for p in self.files(name))

    def pic(self, name, width, alt, extra=' loading="lazy" decoding="async"', sources=''):
        big = self.files(name)[-1]
        w, h = size(big)
        img = f'<img class="win" src="{self.root}img/{self.lang}/{os.path.basename(big)}" srcset="{self.srcset(name)}" sizes="(max-width:800px) 820px, {width}" width="{w}" height="{h}" alt="{html.escape(self.t[alt])}"{extra}>'
        return f'<picture>{sources}{img}</picture>' if sources else img

    def by_screen(self, wide, narrow, alt, extra, dark=False):
        """A window of its own shape for phones; for the dark look a dark window."""
        src = lambda media, name, sizes: f'<source media="{media}" srcset="{self.srcset(name)}" sizes="{sizes}" width="{size(self.files(name)[-1])[0]}" height="{size(self.files(name)[-1])[1]}">'
        s = ''
        if dark:
            s += src('(max-width:800px) and (prefers-color-scheme:dark)', narrow + '-dark', '100vw') + src('(prefers-color-scheme:dark)', wide + '-dark', '1152px')
            wide, narrow = wide + '-light', narrow + '-light'
        return self.pic(wide, '1152px', alt, extra, s + src('(max-width:800px)', narrow, '100vw'))

    def make(self, body):
        t = self.t
        if 'qa' in t:
            t['hero'] = self.by_screen('hero', 'narrow', 'heroAlt', ' fetchpriority="high"', True)
            t['find'] = self.by_screen('search', 'search-narrow', 'findAlt', ' loading="lazy" decoding="async"')
            t['moreList'] = ''.join(f'<div><dt>{html.escape(a)}</dt><dd>{html.escape(b)}</dd></div>' for a, b in t['more'])
            t['qaList'] = ''.join(f'<details{"" if i else " open"}><summary>{html.escape(q)}</summary><p>{a.replace("{privacy}", t["privacy"]).replace("{latest}", t["latest"])}</p></details>' for i, (q, a) in enumerate(t['qa']))
            t['buttons'] = ''.join(f'<button type="button" data-k="{k}" data-g="{g}" data-t="{c}" aria-pressed="{"false" if i else "true"}"><i style="--c:{r}"></i>{n}</button>' for i, (k, n, r, g, c) in enumerate(THEMES))

        def put(m):
            a = m[1].split()
            if a[0] == 'pic':
                return self.pic(a[1], a[2], a[3])
            if a[0] == 'film':
                at = f'{self.root}img/{self.lang}/{a[1]}'
                return (f'<video class="win" width="{a[2]}" height="{a[3]}" muted playsinline controls preload="none" poster="{at}.webp" aria-label="{html.escape(t[a[4]])}"><source src="{at}.mp4" type="video/mp4">{t["dragNo"]}</video>\n'
                        f'<button type="button" class="play" hidden data-play="{t["play"]}" data-pause="{t["pause"]}" data-again="{t["again"]}">{t["play"]}</button>')
            if a[0] == 'scene':
                return scene(a[1])
            return orb() if a[0] == 'orb' else t[a[0]]
        return re.sub(r'\{\{([^}]+)\}\}', put, read('head.html') + body)


def policy(mark):
    """The part of PRIVACY.md in one language, from its heading to the next one. Only what the file uses: paragraphs, one level of lists, bold, italics, code, links."""
    with open(os.path.join(HERE, '..', 'PRIVACY.md'), encoding='utf-8') as f:
        text = f.read().replace('\r', '')
    text = re.split(r'\n## ', text.split(mark + '\n', 1)[1])[0]

    def line(s):
        s = html.escape(s, quote=False)
        keep = []
        s = re.sub(r'`([^`]+)`', lambda m: keep.append(m[1]) or f'\0{len(keep) - 1}\0', s)
        s = re.sub(r'\[([^\]]+)\]\((https://[^)\s]+)\)', r'<a href="\2">\1</a>', s)
        s = re.sub(r'\*\*(.+?)\*\*', r'<strong>\1</strong>', s)
        s = re.sub(r'\*(.+?)\*', r'<em>\1</em>', s)
        return re.sub('\0(\\d+)\0', lambda m: f'<code>{keep[int(m[1])]}</code>', s)
    out = []
    for block in re.split(r'\n\s*\n', text.strip()):
        rows = block.split('\n')
        out.append('<ul>' + ''.join(f'<li>{line(r[2:])}</li>' for r in rows) + '</ul>' if all(r.startswith('- ') for r in rows) else f'<p>{line(" ".join(rows))}</p>')
    return '\n'.join(out)


def main(out):
    if os.path.exists(os.path.join(out, 'build.py')):
        raise SystemExit('not into the folder of the sources')
    os.makedirs(out, exist_ok=True)
    for f in ('style.css', 'site.js'):
        shutil.copyfile(os.path.join(HERE, f), os.path.join(out, f))
    shutil.copytree(os.path.join(HERE, 'img'), os.path.join(out, 'img'), dirs_exist_ok=True)
    for lang in ('en', 'uk'):
        t = json.loads(read(lang + '.json'))
        for sub, body, title, desc in (('', 'page.html', t['title'], t['desc']), ('privacy/', 'privacy.html', f"{t['privTitle']} · {t['name']}", t['privDesc'])):
            here = t['home'] + sub
            page = Page(t if not sub else {k: v for k, v in t.items() if k != 'qa'}, '../' * here.count('/'), here, t['otherHome'] + sub, sub, title, desc)
            if sub:
                page.t['policy'] = policy(t['privMark'])
            os.makedirs(os.path.join(out, here), exist_ok=True)
            with open(os.path.join(out, here, 'index.html'), 'w', encoding='utf-8', newline='\n') as f:
                f.write(page.make(read(body)))
            print(here or '/', 'ready')


if __name__ == '__main__':
    main(sys.argv[1])
