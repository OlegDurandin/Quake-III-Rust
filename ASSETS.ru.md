[English](ASSETS.md) · **Русский**

# Ассеты

Здесь перечислены все изображения, модели, карты и звуки нового контента с
источником и лицензией каждого. Правило: ни один ассет и ни один товарный
знак Quake III в наш контент не попадает. Каждый ассет либо оригинальный,
либо CC0, и попадает в этот список до коммита или сборки.

## Откуда контент

Пока весь контент **оригинальный и создан кодом**. Функции из таблицы ниже
вычисляют каждый тексель и каждую вершину; ничего не скопировано из
чужих изображений, моделей или карт. Всё это в крейте
[`q3-content`](crates/q3-content). Команда
`cargo run --release -p q3-content --bin refroom -- target/refroom`
записывает файлы в `target/refroom/quake3/baseq3/`. Сами файлы в
репозиторий не кладутся, исходник — код. Код и всё, что он создаёт, как и
остальной репозиторий, под лицензией GPL-2.0-or-later.

| Файлы | Чем создан | Лицензия |
|---|---|---|
| `textures/refroom/concrete.tga`, `_n.png`, `_orm.png` | `materials::concrete`: пятна из шума, зерно и выбоины | оригинал, GPL-2.0-or-later |
| `textures/refroom/plaster.*` | `materials::plaster`: облака шума, рельеф от шпателя | оригинал, GPL-2.0-or-later |
| `textures/refroom/tiles.*` | `materials::tiles`: глазурованная плитка 4 x 4, утопленные швы | оригинал, GPL-2.0-or-later |
| `textures/refroom/metal_panel.*` | `materials::metal_panel`: шлифованная сталь, швы, заклёпки | оригинал, GPL-2.0-or-later |
| `textures/refroom/wood.*` | `materials::wood`: доски, волокна, щели | оригинал, GPL-2.0-or-later |
| `textures/refroom/painted_metal.*` | `materials::painted_metal`: потёртая красная краска, рёбра | оригинал, GPL-2.0-or-later |
| `env/refroom/sky_*.tga` | `room::sky_images`: градиент неба | оригинал, GPL-2.0-or-later |
| `models/refroom/crate.glb` | `props::crate_box` (внутри карты дерева) | оригинал, GPL-2.0-or-later |
| `models/refroom/barrel.glb` | `props::barrel`: тело вращения по профилю (крашеный металл) | оригинал, GPL-2.0-or-later |
| `models/refroom/lamp.glb` | `props::lamp`: абажур, шнур, лампочка (`materials::enamel`) | оригинал, GPL-2.0-or-later |
| `models/refroom/sphere_d0..4.glb`, `sphere_m0..4.glb` | `props::sphere`: шары-образцы материалов (только множители) | оригинал, GPL-2.0-or-later |
| `scripts/refroom.shader` | `room::shader_text`: небо и лампочка | оригинал, GPL-2.0-or-later |
| `maps/refroom.map`, `.bsp` | `room::map_text`, собрана Rust-версией q3map (BSP, vis, light) | оригинал, GPL-2.0-or-later |

### Ferrovane (этап 5)

Данные оригинальной игры ([GAME.ru.md](GAME.ru.md)) делаются так же,
крейтом [`fv-content`](crates/fv-content):
`cargo run --release -p fv-content --bin fvdata -- <base path>` пишет
`<base path>/ferrovane/`. Больше игра ничего не читает.

| Файлы | Чем сделаны | Лицензия |
|---|---|---|
| `default.cfg` | `DEFAULT_CFG`: привязки клавиш и настройки, написанные для игры | оригинал, GPL-2.0-or-later |
| `gfx/2d/bigchars.tga` | `font::sheet`: свои матричные глифы 5×9, квадратные точки-лампы | оригинал, GPL-2.0-or-later |
| `gfx/fv/console.tga`, `glow.tga` | `console_image`, `glow_image`: стальные панели, заклёпки, отсвет печи | оригинал, GPL-2.0-or-later |
| `gfx/fv/menuback.tga` | `menuback_image`: силуэт литейного цеха на фоне отсвета расплава | оригинал, GPL-2.0-or-later |
| `scripts/fv_engine.shader` | `SHADERS`: консоль, фон меню, лист символов, white | оригинал, GPL-2.0-or-later |
| `models/players/drone/*`, `scripts/fv_drone.shader` | `drone`: три MD3-части ремонтного дрона, позы, `animation.cfg`, скины, текстуры корпуса и иконки, шейдеры линзы | оригинал, GPL-2.0-or-later |
| `models/fv/weapons/*`, `models/fv/items/*`, `models/fv/*.tga`, `models/gibs/*`, `icons/fv/*`, `scripts/fv_kit.shader` | `kit`: вспышки оружия, рука по умолчанию, сгусток шлака, подбираемые предметы, обломки, текстуры металла и вспышек, иконки, шейдеры | оригинал, GPL-2.0-or-later |
| `textures/fv/concrete.*`, `metal_panel.*`, `painted_metal.*` | `materials` эталонной комнаты (выше) | оригинал, GPL-2.0-or-later |
| `textures/fv/scorched_steel.*` | `arena::scorched_steel`: полосы цветов побежалости, копоть, кованый рельеф | оригинал, GPL-2.0-or-later |
| `textures/fv/slag.tga`, `lamp.tga` | `arena::slag`: расплав под треснувшей коркой; `arena::lamp`: рассеиватель за проволочной решёткой | оригинал, GPL-2.0-or-later |
| `env/fv/sky_*.tga` | `arena::sky_images`: бледная холодная облачность | оригинал, GPL-2.0-or-later |
| `scripts/fv_arena.shader` | `arena::shader_text`: небо, шлак, лампа, триггер прыжковых площадок | оригинал, GPL-2.0-or-later |
| `maps/fv_pour_hall.bsp` | `arena::map_text` (Pour Hall), скомпилирована Rust-q3map (BSP, vis, light) | оригинал, GPL-2.0-or-later |
| `models/fv/weapons/<оружие>{,_barrel,_hand}.md3`, `models/fv/gun/*` (цвет, `_n`, `_orm`), `scripts/fv_guns.shader` | `guns` и `sdf`: шесть стволов, вылепленных из полей расстояний, вращающаяся катушка Pulse Carbine, анимированные положения в руке, заряд Coil Lance, восемнадцать PBR-материалов из шума (шесть приглушённых красок, фосфатированная сталь, перфорированная сталь кожухов, чёрный полимер, воронёная сталь, стёртая сталь рёбер, медные обмотки, латунь, резина, предупреждающие полосы, керамика, оплётка кабеля, копоть) | оригинал, GPL-2.0-or-later |
| `sound/**/*.wav` (147 файлов), `music/fv_theme.wav`, `music/fv_arena.wav` | `sound`: все звуки и обе музыкальные дорожки, синтезированные из генераторов, шума, фильтров и огибающих; музыка написана для Ferrovane | оригинал, GPL-2.0-or-later |
| `models/weaphits/{bullet,ring02,boom01}.md3` | `effects`: плоские карточки, на которых cgame рисует взрывы и попадания | оригинал, GPL-2.0-or-later |
| `maps/fv_pour_hall.aas` | навигация ботов, собранная из `.bsp` Rust-bspc | оригинал, GPL-2.0-or-later |
| `botfiles/*`, `scripts/bots.txt` | `bots`: конфиги оружия и предметов, `fv_bot.h`, характеры дронов, веса оружия и предметов и реплики, написанные для этой игры | оригинал, GPL-2.0-or-later |
| `gfx/2d/numbers/*_32b.tga`, `gfx/2d/crosshaira..j.tga` | `hud`: цифры HUD матричными глифами, десять прицелов | оригинал, GPL-2.0-or-later |
| `menu/art/font1_prop*.tga`, `font2_prop.tga`, `menu/tab/*.tga`, `menu/art/skill1..5.tga`, `menu/art/unknownmap.tga`, `gfx/2d/{select,net,defer,backtile,colorbar}.tga`, `icons/noammo.tga`, `gfx/fv/{detail,disconnected,lagometer,medal_*}.tga`, `scripts/fv_hud.shader` | `hud`: пропорциональный и крупный шрифты матричными глифами (ячейки по `PROP_MAP` из cgame), заголовки таблицы очков, значки сложности, медали, экран загрузки и значки лагов | оригинал, GPL-2.0-or-later |
| `gfx/fv/mark_*.tga`, `smoke.tga`, `tracer.tga`, `sparks.tga`, `droplet.tga`, `view_oil.tga`, `bubble.tga`, `balloon.tga`, `lance_core.tga`, `ring*.tga`, `arc.tga`, `spark_cyan.tga`, `slag_burst.tga`, `scripts/fv_effects.shader` | `effects`: следы на стенах, тени, масло, дым, трассер, искры попаданий, облачко чата, луч и кольца Coil Lance, дуга Arc Welder, вспышка Slag Lobber | оригинал, GPL-2.0-or-later |

## Через какие инструменты проходит контент

Это библиотеки кода, а не ассеты: крейт `gltf` (MIT или Apache-2.0) читает
glTF, крейт `png` (MIT или Apache-2.0) читает и пишет PNG.

## Что пока не наше

Эталонная комната запускается поверх retail `baseq3`, из которого пока
берутся собственные файлы игры: модели игроков, оружие, предметы, HUD,
звуки и меню. Они не входят в комнату и не распространяются. На этапе 5
их заменит оригинальная игра.

## Как добавить ассет

1. Сделать его самому или взять только из источника CC0 (например,
   Poly Haven, ambientCG или Kenney).
2. Добавить строку в таблицу выше: файлы, URL источника или функцию,
   которая его создаёт, автора и лицензию.
3. Сторонние файлы CC0 класть в `assets/<источник>/`, а рядом текст
   лицензии.
