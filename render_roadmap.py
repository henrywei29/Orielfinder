"""把 roadmap.json 画成首页用的路线图（中英文 × 浅色深色，共 4 张 SVG）。只用 Python 标准库。
样子取自 OrielFolder 自己的分栏窗口：每一列是一个阶段。
用法：python render_roadmap.py [输出目录]"""
import json, os, sys
from html import escape

HERE = os.path.dirname(os.path.abspath(__file__))
OUT = sys.argv[1] if len(sys.argv) > 1 else HERE
D = json.load(open(os.path.join(HERE, 'roadmap.json'), encoding='utf-8'))
FONT = "-apple-system, 'Segoe UI', 'Noto Sans', 'PingFang SC', 'Microsoft YaHei', Helvetica, Arial, sans-serif"
W, M, TOP, HEAD, FOOT, IND = 960, 30, 92, 50, 38, 42     # 总宽、外边距、标题栏+地址栏、列头、状态栏、文字缩进
THEMES = {
    'light': dict(bg='#ffffff', bar='#f4f6fa', line='#dfe4ea', soft='#f4f7fb', fg='#1f2328', sub='#5d6773', chip='#ffffff', sel='#a3cdf0', selfg='#12324d',
                  shipped='#2e9e5b', next='#1a7fd4', planned='#8b6fd8', grad=('#cfe3fb', '#e6dcfa', '#fde3dc'), shadow='#27304d', so='.22'),
    'dark': dict(bg='#202124', bar='#2a2b2f', line='#3a3c42', soft='#26282c', fg='#eceef1', sub='#a2a9b3', chip='#202124', sel='#1d4f7c', selfg='#eaf4ff',
                 shipped='#4cc27c', next='#5cb0f5', planned='#ae97f0', grad=('#1a2a4a', '#2b2150', '#3b2440'), shadow='#000000', so='.5'),
}
T = [dict(name='路线图', count='{n} 个项目', upd='更新于 {u}', ask='想先要哪一项？提 Issue 告诉我们'),
     dict(name='Roadmap', count='{n} items', upd='Updated {u}', ask='Want something sooner? Open an issue')]


def width(s, size):
    return sum(size if ord(ch) > 0x2e80 else size * (.3 if ch in " .,'il|" else .56) for ch in s)


def wrap(s, size, room):
    parts, lines, cur = [], [], ''
    for ch in s:                                  # 中文逐字、英文逐词断行
        if parts and ch != ' ' and ord(ch) < 0x2e80 and ord(parts[-1][-1]) < 0x2e80 and parts[-1][-1] != ' ':
            parts[-1] += ch
        else:
            parts.append(ch)
    for p in parts:
        if cur and width(cur + p, size) > room and p not in '，。？、':
            lines.append(cur.strip()); cur = p.lstrip()
        else:
            cur += p
    return lines + [cur.strip()]


def folder(x, y, s=1.0):
    return (f'<g transform="translate({x} {y}) scale({s})"><path d="M0 3a2 2 0 0 1 2-2h5l2 2.4h7a2 2 0 0 1 2 2V13a2 2 0 0 1-2 2H2a2 2 0 0 1-2-2z" fill="#f2b632"/>'
            f'<path d="M0 6.2h18V13a2 2 0 0 1-2 2H2a2 2 0 0 1-2-2z" fill="#ffd566"/></g>')


def icon(kind, cx, cy, c):
    k = c[kind]
    if kind == 'shipped':
        return f'<circle cx="{cx}" cy="{cy}" r="8" fill="{k}"/><path d="M{cx - 3.6} {cy + .2}l2.6 2.7 4.8-5.4" fill="none" stroke="{c["bg"]}" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"/>'
    if kind == 'next':
        return f'<circle cx="{cx}" cy="{cy}" r="8" fill="{k}"/><path d="M{cx} {cy + 4}v-7.6M{cx - 3.2} {cy - .6}l3.2-3.2 3.2 3.2" fill="none" stroke="{c["bg"]}" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"/>'
    return f'<circle cx="{cx}" cy="{cy}" r="7.2" fill="none" stroke="{k}" stroke-width="1.7" stroke-dasharray="3.1 2.55"/>'


def render(lang, c):
    o, t, ww = [], T[lang], W - 2 * M
    cols = D['columns']; cw = ww / len(cols)

    def text(x, y, s, size, fill, weight=400, anchor='start'):
        o.append(f'<text x="{x:.1f}" y="{y:.1f}" font-size="{size}" font-weight="{weight}" fill="{fill}" text-anchor="{anchor}">{escape(s)}</text>')

    def rows(col):
        r = []
        for it in col['items']:
            a, b = wrap(it['title'][lang], 14.5, cw - IND - 14), wrap(it['text'][lang], 12.5, cw - IND - 14)
            r.append((a, b, 18 + 19 * len(a) + 17 * len(b)))
        return r

    data = [rows(col) for col in cols]
    body = HEAD + max(sum(r[2] for r in rs) for rs in data) + 14
    wh = TOP + body + FOOT; H = round(wh + 2 * M)
    x0, y0 = M, M
    # 标签页和窗口按钮
    o.append(f'<path d="M{x0} {y0 + TOP}V{y0 + 12}a12 12 0 0 1 12-12h{ww - 24}a12 12 0 0 1 12 12v{TOP - 12}z" fill="{c["bar"]}"/>')
    tw = 74 + width(t['name'], 14)
    o.append(f'<rect x="{x0 + 14}" y="{y0 + 9}" width="{tw:.0f}" height="31" rx="8" fill="{c["chip"]}" stroke="{c["line"]}"/>' + folder(x0 + 26, y0 + 17))
    text(x0 + 52, y0 + 29.5, t['name'], 14, c['fg'], 600)
    bx = x0 + ww - 30
    o.append(f'<g fill="none" stroke="{c["sub"]}" stroke-width="1.3"><path d="M{bx - 84} {y0 + 24}h11"/><rect x="{bx - 42}" y="{y0 + 19}" width="10" height="10" rx="1.5"/><path d="M{bx} {y0 + 19}l10 10m0-10l-10 10"/></g>')
    # 地址栏
    o.append(f'<rect x="{x0 + 14}" y="{y0 + 50}" width="{ww - 28}" height="31" rx="8" fill="{c["chip"]}" stroke="{c["line"]}"/>')
    text(x0 + 28, y0 + 70.5, 'OrielFolder', 13.5, c['fg'], 600)
    o.append(f'<path d="M{x0 + 116} {y0 + 62}l3.6 3.8-3.6 3.8" fill="none" stroke="{c["sub"]}" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round"/>')
    text(x0 + 130, y0 + 70.5, t['name'], 13.5, c['fg'])
    top = y0 + TOP
    o.append(f'<path d="M{x0} {top}h{ww}" stroke="{c["line"]}"/>')
    for i, (col, rs) in enumerate(zip(cols, data)):
        x, k, on = x0 + cw * i, c[col['status']], col['status'] == 'next'
        if i:
            o.append(f'<path d="M{x:.1f} {top}v{body}" stroke="{c["line"]}"/>')
        # 列头：像选中的文件夹行
        fg = c['selfg'] if on else c['fg']
        o.append(f'<rect x="{x + 8:.1f}" y="{top + 8}" width="{cw - 16:.1f}" height="34" rx="6" fill="{c["sel"] if on else c["soft"]}"/><rect x="{x + 8:.1f}" y="{top + 14}" width="4" height="22" rx="2" fill="{k}"/>' + folder(round(x + 21, 1), top + 17))
        text(x + 48, top + 30, col['title'][lang], 14.5, fg, 700)
        if col['tag']:
            text(x + 58 + width(col['title'][lang], 14.5), top + 30, col['tag'], 13.5, fg)
        text(x + cw - 34, top + 30, str(len(rs)), 13.5, fg, anchor='end')
        o.append(f'<path d="M{x + cw - 25:.1f} {top + 21}l4 4.2-4 4.2" fill="none" stroke="{fg}" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round"/>')
        y = top + HEAD
        for j, (a, b, h) in enumerate(rs):
            if j % 2:
                o.append(f'<rect x="{x + 8:.1f}" y="{y}" width="{cw - 16:.1f}" height="{h}" rx="6" fill="{c["soft"]}"/>')
            o.append(icon(col['status'], round(x + 25, 1), y + 19, c))
            yy = y + 24
            for s in a:
                text(x + IND, yy, s, 14.5, c['fg'], 600); yy += 19
            for s in b:
                text(x + IND, yy, s, 12.5, c['sub']); yy += 17
            y += h
    # 状态栏
    yb = top + body
    o.append(f'<path d="M{x0} {yb}h{ww}" stroke="{c["line"]}"/>')
    n = t['count'].format(n=sum(len(r) for r in data))
    text(x0 + 18, yb + 24, f"{n}  |  {t['upd'].format(u=D['updated'])}", 12.5, c['sub']); text(x0 + ww - 18, yb + 24, t['ask'], 12.5, c['sub'], anchor='end')
    g = c['grad']
    return (f'<svg xmlns="http://www.w3.org/2000/svg" width="{W}" height="{H}" viewBox="0 0 {W} {H}" role="img" aria-label="OrielFolder {t["name"]}" font-family="{FONT}">\n'
            f'<defs><linearGradient id="g" x1="0" y1="0" x2="1" y2="1"><stop offset="0" stop-color="{g[0]}"/><stop offset=".55" stop-color="{g[1]}"/><stop offset="1" stop-color="{g[2]}"/></linearGradient>'
            f'<filter id="s" x="-10%" y="-10%" width="120%" height="125%"><feDropShadow dx="0" dy="8" stdDeviation="11" flood-color="{c["shadow"]}" flood-opacity="{c["so"]}"/></filter></defs>\n'
            f'<rect width="{W}" height="{H}" rx="14" fill="url(#g)"/>\n<rect x="{x0}" y="{y0}" width="{ww}" height="{wh}" rx="12" fill="{c["bg"]}" filter="url(#s)"/>\n' + '\n'.join(o) + f'\n<rect x="{x0}" y="{y0}" width="{ww}" height="{wh}" rx="12" fill="none" stroke="{c["line"]}"/>\n</svg>\n')


for i, lang in enumerate(('zh', 'en')):
    for name, c in THEMES.items():
        with open(os.path.join(OUT, f'roadmap-{lang}-{name}.svg'), 'w', encoding='utf-8', newline='\n') as f:
            f.write(render(i, c))
