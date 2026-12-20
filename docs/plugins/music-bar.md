# 音乐频谱条（music.bar v1）

无脚本资源插件，启用后在音乐岛的歌词条上叠加律动频谱，并提供上一首 / 播放暂停 / 下一首快捷控制。未启用或卸载后恢复原生歌词条。只能启用一个音乐频谱条。请在支持本能力的本体发布后再上架插件。

维护者负责清单、频谱配置、设置项、封面和插件版本，不需要提交脚本或音频数据。本体根据播放状态绘制律动动画并处理媒体控制。动画不采集音频，插件也不读取曲目信息。

## plugin.json

```json
{
  "id": "author.music-bar",
  "name": "律动频谱与快捷切歌",
  "author": "Author",
  "version": "1.0.0",
  "api": 1,
  "runtime": "assets",
  "entry": "music-bar.json",
  "cover": "cover.png",
  "owner": "music",
  "capabilities": [
    "music.bar",
    "settings"
  ],
  "dataVersion": 1,
  "permissions": {},
  "settings": [
    {
      "key": "spectrum_style",
      "label": "频谱样式",
      "type": "choice",
      "default": "wave",
      "choices": [
        {"value": "bars", "label": "经典竖条"},
        {"value": "wave", "label": "声波曲线"},
        {"value": "mirror", "label": "对称频谱"},
        {"value": "dots", "label": "律动圆点"}
      ]
    },
    {
      "key": "spectrum_color",
      "label": "频谱颜色",
      "type": "choice",
      "default": "accent",
      "choices": [
        {"value": "theme", "label": "跟随皮肤"},
        {"value": "accent", "label": "主题强调色"},
        {"value": "artwork", "label": "专辑封面色"},
        {"value": "custom", "label": "自定义主题蓝"}
      ]
    },
    {
      "key": "bar_count",
      "label": "频谱密度",
      "type": "number",
      "default": "7",
      "min": 5,
      "max": 9,
      "step": 1,
      "precision": 0,
      "unit": "根"
    },
    {
      "key": "quick_controls",
      "label": "快捷控制",
      "type": "choice",
      "default": "prev_play_next",
      "choices": [
        {"value": "prev_play_next", "label": "上一首 / 播停 / 下一首"},
        {"value": "prev_next", "label": "仅上下曲（点频谱播停）"},
        {"value": "off", "label": "仅显示频谱"}
      ]
    },
    {
      "key": "controls_visibility",
      "label": "控制栏显示",
      "type": "choice",
      "default": "always",
      "choices": [
        {"value": "always", "label": "常驻歌词条"},
        {"value": "hover", "label": "悬停频谱区显现"}
      ]
    }
  ]
}
```

## music-bar.json

```json
{
  "version": 1,
  "spectrum": {
    "style": "wave",
    "color": "accent",
    "bars": 7,
    "customColor": "#3EACFA"
  },
  "controls": {
    "mode": "prev_play_next",
    "visibility": "always"
  },
  "spectrumStyleSetting": "spectrum_style",
  "spectrumColorSetting": "spectrum_color",
  "barCountSetting": "bar_count",
  "quickControlsSetting": "quick_controls",
  "controlsVisibilitySetting": "controls_visibility"
}
```

### 字段说明

| 字段 | 类型 | 默认 | 说明 |
|---|---|---|---|
| `spectrum.style` | string | `wave` | 频谱样式：`bars` / `wave` / `mirror` / `dots`。 |
| `spectrum.color` | string | `accent` | 频谱颜色：`theme`（跟随皮肤）/ `accent`（主题强调色）/ `artwork`（专辑封面色）/ `custom`（固定色）。 |
| `spectrum.customColor` | string | `#3EACFA` | `color` 为 `custom` 时的固定颜色，格式 `#RRGGBB`。 |
| `spectrum.bars` | number | `7` | 频谱密度，5–9 根。 |
| `controls.mode` | string | `prev_play_next` | 快捷控制：`prev_play_next` / `prev_next`（点频谱播停）/ `off`（仅显示频谱）。 |
| `controls.visibility` | string | `always` | 控制栏显示：`always`（常驻歌词条）/ `hover`（悬停频谱区显现）。 |
| `spectrumStyleSetting` | string | `spectrum_style` | 关联的设置 key，可省略。 |
| `spectrumColorSetting` | string | `spectrum_color` | 关联的设置 key，可省略。 |
| `barCountSetting` | string | `bar_count` | 关联的设置 key，可省略。 |
| `quickControlsSetting` | string | `quick_controls` | 关联的设置 key，可省略。 |
| `controlsVisibilitySetting` | string | `controls_visibility` | 关联的设置 key，可省略。 |

全部 `*Setting` 字段均可省略，省略时使用各自默认值，本体按设置值实时覆盖对应字段。

## 验收

换用浅色皮肤与深色皮肤各验证频谱颜色四档的显示效果。禁用插件后音乐岛恢复原生歌词条，频谱与控制不残留。验证快捷控制三档的点击行为（含点频谱播停），以及悬停显现模式下控制栏的进出场。
