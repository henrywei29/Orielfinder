# 路线图分支

这个分支只存首页「路线图」用的图片，不合并到其他分支。

| 文件 | 用途 |
|---|---|
| `roadmap.json` | 内容：每一列的标题和项目 |
| `render_roadmap.py` | 把 JSON 画成图片（Python 3，只用标准库） |
| `roadmap-{zh,en}-{light,dark}.svg` | 首页显示的图片：中英文，浅色和深色 |

## 更新方法

1. 改 `roadmap.json`：`updated` 写当天日期；`columns` 依次为已发布（`shipped`）、下个版本（`next`）、计划中（`planned`），下个版本的范围还没定时可以先不写这一列，`tag` 写版本号，每个文字都按中文、英文的顺序写。
2. 运行 `python render_roadmap.py`，在浏览器里打开四张 SVG，确认文字没有重叠或超出。
3. JSON 和四张 SVG 一起提交并推送。首页几分钟后显示新图。项目有增减时，`main` 里两份 README 的图片说明（alt）也要跟着改。

只写用户能感受到的大项，小修复写在 Release 说明里。发布新版本后，把「下个版本」的项目移到「已发布」，替换掉上一版的内容，再填新的下个版本。
