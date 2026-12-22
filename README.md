# 路线图分支

这个分支只存首页「路线图」用的图片，不合并到其他分支。

| 文件 | 用途 |
|---|---|
| `roadmap.json` | 内容：每一项的标题、说明和进度 |
| `render_roadmap.py` | 把 JSON 画成图片（Python 3，只用标准库） |
| `roadmap-{zh,en}-{light,dark}.svg` | 首页显示的图片：中英文，浅色和深色 |

## 更新方法

1. 改 `roadmap.json`：`updated` 写当天日期，`release` 写最新正式版本，`stage` 是 1 到 5（计划、设计、开发、测试、发布）。
2. 运行 `python render_roadmap.py`，在浏览器里打开四张 SVG，确认文字没有重叠或超出。
3. JSON 和四张 SVG 一起提交并推送。首页几分钟后显示新图，不用改 `main`。

只写用户能感受到的大项，小修复写在 Release 说明里。发布新版本后，删掉已经发布的项目。
