"""把 roadmap.json 画成首页用的路线图（中英文 × 浅色深色，共 4 张 SVG）。只用 Python 标准库。
用法：python render_roadmap.py [输出目录]"""
import json, os, sys
from html import escape

HERE = os.path.dirname(os.path.abspath(__file__))
OUT = sys.argv[1] if len(sys.argv) > 1 else HERE
D = json.load(open(os.path.join(HERE, 'roadmap.json'), encoding='utf-8'))
FONT = "-apple-system, 'Segoe UI', 'Noto Sans', 'PingFang SC', 'Microsoft YaHei', Helvetica, Arial, sans-serif"
W, PAD, ROW, X0, X1 = 960, 36, 62, 520, 890
THEMES = {
    'light': dict(bg='#ffffff', line='#d8dee6', soft='#eef1f5', fg='#1f2328', sub='#59636e', off='#d5dbe3', blue='#2f7de1', purple='#8250df', bluebg='#eaf3ff', purplebg='#f5efff'),
    'dark': dict(bg='#0d1117', line='#3d444d', soft='#21262d', fg='#f0f6fc', sub='#9198a1', off='#3d444d', blue='#58a6ff', purple='#ab7df8', bluebg='#12233b', purplebg='#241a3d'),
}
T = [dict(name='路线图', left='最新版本 {r} · 更新于 {u}', right='想先要哪一项？欢迎提 Issue 告诉我们'),
     dict(name='Roadmap', left='Latest version {r} · Updated {u}', right='Want something sooner? Open an issue')]


def render(lang, c):
    o, t = [], T[lang]

    def text(x, y, s, size, fill, weight=400, anchor='start'):
        o.append(f'<text x="{x}" y="{y}" font-size="{size}" font-weight="{weight}" fill="{fill}" text-anchor="{anchor}">{escape(s)}</text>')

    n = len(D['stages']); xs = [X0 + (X1 - X0) * i / (n - 1) for i in range(n)]
    text(PAD, 58, 'OrielFolder', 28, c['fg'], 700); text(PAD + 172, 58, t['name'], 28, c['sub'])
    y = 84
    o.append(f'<path d="M0.5 {y}H{W - .5}" stroke="{c["line"]}"/>')
    for x, s in zip(xs, D['stages']):
        text(round(x, 1), y + 29, s[lang], 14, c['sub'], 600, 'middle')
    y += 46
    for g in D['groups']:
        k = c[g['color']]
        o.append(f'<rect x="20" y="{y}" width="{W - 40}" height="36" rx="8" fill="{c[g["color"] + "bg"]}"/><circle cx="{PAD + 5}" cy="{y + 18}" r="5" fill="{k}"/>')
        o.append(f'<text x="{PAD + 20}" y="{y + 23}" font-size="15" font-weight="700" fill="{k}">{escape(g["title"][lang])}<tspan dx="12" font-size="13" font-weight="400" fill="{c["sub"]}">{escape(g["note"][lang])}</tspan></text>')
        y += 36
        for i, it in enumerate(g['items']):
            if i:
                o.append(f'<path d="M{PAD} {y}H{W - PAD}" stroke="{c["soft"]}"/>')
            text(PAD, y + 27, it['title'][lang], 16, c['fg'], 600); text(PAD, y + 48, it['text'][lang], 13, c['sub'])
            cy, s = y + ROW / 2, it['stage'] - 1
            o.append(f'<path d="M{xs[0]} {cy}H{xs[-1]}" stroke="{c["off"]}" stroke-width="4" stroke-linecap="round"/>')
            if s:
                o.append(f'<path d="M{xs[0]} {cy}H{xs[s]:.1f}" stroke="{k}" stroke-width="4" stroke-linecap="round"/>')
            for j, x in enumerate(xs):
                if j == s:
                    o.append(f'<circle cx="{x:.1f}" cy="{cy}" r="8" fill="{c["bg"]}" stroke="{k}" stroke-width="5"/>')
                else:
                    o.append(f'<circle cx="{x:.1f}" cy="{cy}" r="5" fill="{k if j < s else c["bg"]}" stroke="{k if j < s else c["off"]}" stroke-width="2"/>')
            y += ROW
        y += 14
    o.append(f'<path d="M0.5 {y}H{W - .5}" stroke="{c["line"]}"/>')
    text(PAD, y + 29, t['left'].format(r=D['release'], u=D['updated']), 13, c['sub']); text(W - PAD, y + 29, t['right'], 13, c['sub'], anchor='end')
    H = y + 48
    return (f'<svg xmlns="http://www.w3.org/2000/svg" width="{W}" height="{H}" viewBox="0 0 {W} {H}" role="img" aria-label="OrielFolder {t["name"]}" font-family="{FONT}">\n'
            f'<rect x="0.5" y="0.5" width="{W - 1}" height="{H - 1}" rx="14" fill="{c["bg"]}" stroke="{c["line"]}"/>\n' + '\n'.join(o) + '\n</svg>\n')


for i, lang in enumerate(('zh', 'en')):
    for name, c in THEMES.items():
        with open(os.path.join(OUT, f'roadmap-{lang}-{name}.svg'), 'w', encoding='utf-8', newline='\n') as f:
            f.write(render(i, c))
