[English](PARITY.md) · **Русский**

# Quake III: из BSP в AAS

Соберите и запустите нативный компилятор из корня репозитория. Сначала создайте выходной каталог.

```sh
cargo build --release -p q3-map --bin bspc
mkdir -p target/aas-out
target/release/bspc -threads 4 -output target/aas-out -bsp2aas target/maps/quake3/baseq3/maps/rq3dm1.bsp
cargo test --release -p q3-map --lib bsp_to_aas_parity -- --nocapture
cargo build --release -p quake3
/usr/bin/python3 crates/q3-map/src/aas/bot_match.py
```

Дифференциальный тест использует локальный исполняемый файл на C `target/map-tools/bin/bspc`, сгенерированные BSP в `target/maps/quake3/baseq3/maps` и retail-паки в `../Quake-III-Arena/build/baseq3`. Он компилирует каждый вход во временном каталоге, проверяет контрольную сумму BSP при загрузке AAS и сэмплирует 256 детерминированных пар мировых позиций. Каждая позиция берётся из центра эталонной области с исходящими reachability (переходами). Каждый мир ищет собственные номера областей и прокладывает маршруты с `TFL_DEFAULT`. Равные времена включают пары, для которых оба мира сообщают об отсутствии маршрута. Отсутствующие фикстуры пропускаются.

Тест автономного сервера упаковывает свежескомпилированный AAS вместе с его BSP, запускает loopback-выделенный сервер с четырьмя Sarge уровня навыка 3, работает 20 секунд реального времени при timescale 6 и проверяет подбор предметов каждым ботом и убийство бота ботом. Повторный прогон на исправленной сборке зафиксировал 24 события Kill и 94 подбора. Счёт составил 7, 4, 3 и 8. События Kill включают самоубийства.

В проверенном прогоне workspace на arm64 прошли 530 тестов, 0 упали и 2 были проигнорированы. Отдельный прогон q3-botlib прошёл все 94 теста.

## Реализация

| Источник в code/bspc | Реализация на Rust |
|---|---|
| bspc.c, l_utils.c | mod.rs и files.rs обрабатывают отдельные файлы, ввод из PK3, сопоставление с шаблонами и имена выходных файлов |
| l_bsp_q3.c и разбор сущностей BSP | input.rs использует общий читатель BSP и токенизатор скриптов botlib с отключёнными конкатенацией строк и обработкой escape-последовательностей |
| map_q3.c, map.c, aas_map.c | brush.rs и planes.rs преобразуют браши BSP и коллизионные грани кривых, обрабатывают преобразования сущностей, скосы (bevels) и боксы присутствия |
| l_poly.c, csg.c | winding.rs и общий polylib реализуют операции с winding (многоугольниками). csg.rs разбивает и вычитает браши |
| brushbsp.c, tree.c | tree.rs планирует задачи разбиения через общую реализацию Threads |
| portals.c, leakfile.c | portals.rs строит и отсекает порталы, заливает от сущностей, заполняет внешнюю область и записывает путь утечки |
| aas_create.c, aas_gsubdiv.c, aas_areamerging.c, aas_facemerging.c, aas_edgemelting.c, aas_prunenodes.c | areas.rs создаёт, разбивает и объединяет области и грани, сплавляет вершины рёбер и обрезает дерево |
| aas_store.c, aas_cfg.c | store.rs строит индексированные блоки (lump) AAS; config.rs читает значения Q3 по умолчанию и пользовательские структуры botlib |
| be_aas_bspc.c, aas_file.c, botlib/be_aas_optimize.c | backend.rs предоставляет коллизии мира и импорт сущностей, а затем запускает существующие вычисление reachability (переходов) и кластеризацию botlib. optimize.rs уплотняет мир перед тем, как общий сериализатор AAS его запишет |

Компилятор освобождает временное BSP и дерево порталов до расчёта reachability. Он принимает `-freetree` для совместимости с CLI. `-nobrushmerge` и `-noliquids` относятся к другим путям C-утилиты. Вывод охватывает Quake III BSP v46. Отдельные команды `-reach`, `-aasopt` и более старые команды игровых форматов не входят в эту точку входа; `-bsp2aas -optimize` реализована. Нового API botlib не потребовалось.

На rq3dm1 один рабочий поток и четыре рабочих потока с `-breadthfirst` дали побайтно совпадающие файлы AAS. С `-threads 1 -cfg cfgq3-valid.c -optimize` оба исправленных прогона дали одинаковые файлы по 76,124 байта. Эта фикстура использует cfgq3.c, в котором устаревший ключ phys_maxacceleration переименован в phys_walkaccelerate. Прямой ввод из pak0.pk3 также проверялся на q3dm17.

## Сравнение сериализованных данных

Однопоточный эталон, собранный arm64 clang -O2, и релизный Rust на одинаковых входных BSP. `=` означает, что данные совпадают побайтно. Стрелка показывает число записей в эталоне и в Rust, когда длины различаются. Δ — число отличающихся байт в блоках (lump) одинаковой длины. Счётчики включают запись с номером ноль там, где формат её резервирует.

### Свежая сборка на C

q3dm1, q3dm6 и q3ctf1 доходят до повторяющейся плоскости-предка в исходном построителе дерева на C. Диагностическая сборка на C пропускает этого кандидата в SelectSplitSide и продолжает поиск, что соответствует замыслу существующей защиты в Rust. Все остальные столбцы используют стандартный эталон.

| Блок (lump) | rq3dm1 | rq3dm2 | rq3dm3 | q3dm17 | q3dm1 | q3dm6 | q3ctf1 |
|---|---|---|---|---|---|---|---|
| BBoxes | = | = | = | = | = | = | = |
| Vertices | = | = | = | = | = | = | = |
| Planes | = | = | = | = | = | = | = |
| Edges | = | = | = | = | = | = | = |
| EdgeIndex | = | = | = | = | = | = | = |
| Faces | = | = | = | = | = | = | = |
| FaceIndex | = | = | = | = | = | = | = |
| Areas | = | = | = | = | = | = | = |
| AreaSettings | = | = | = | = | = | = | = |
| Reachability | = | = | = | = | = | = | = |
| Nodes | = | = | = | = | = | = | = |
| Portals | = | = | = | = | = | = | = |
| PortalIndex | = | = | = | = | = | = | = |
| Clusters | = | = | = | = | = | = | = |

Сравнения целых файлов (с заголовками):

| Карта | Байт | Префикс SHA-256, одинаковый в обоих файлах |
|---|---:|---|
| rq3dm1 | 194,320 | `bc57e70bdb6b04a3` |
| rq3dm2 | 257,552 | `c0e61a80b363e2b1` |
| rq3dm3 | 9,255,700 | `e761fdc216c6ae7c` |
| q3dm17 | 1,553,068 | `d728250d28069742` |
| q3dm1 | 1,026,960 | `d9976f8ee6a91da9` |
| q3dm6 | 1,638,244 | `ca9264253fefcfad` |
| q3ctf1 | 1,310,648 | `a222e0a8ea5ce1f1` |

### Поставляемые эталонные AAS

В двух столбцах q3ctf1 эталонами служат pak0 и pak4 соответственно. В остальных столбцах используется самый старший из установленных паков, содержащих AAS.

| Блок (lump) | q3dm17 | q3dm1 | q3dm6 | q3ctf1 pak0 | q3ctf1 pak4 |
|---|---|---|---|---|---|
| BBoxes | = | = | = | Δ1 | = |
| Vertices | 0 → 11208 | 0 → 7344 | 0 → 12035 | 10636 → 9599 | 0 → 9599 |
| Planes | 3212 → 3206 | 2530 → 2546 | 3762 → 3794 | 2842 → 2580 | 2620 → 2580 |
| Edges | 1 → 24389 | 1 → 16018 | 1 → 25152 | 22123 → 20106 | 1 → 20106 |
| EdgeIndex | 0 → 71710 | 0 → 44155 | 0 → 72427 | 63644 → 57562 | 0 → 57562 |
| Faces | 1 → 15231 | 1 → 9480 | 1 → 15503 | 13642 → 12420 | 1 → 12420 |
| FaceIndex | 0 → 27078 | 0 → 15977 | 0 → 25565 | 22025 → 20051 | 0 → 20051 |
| Areas | 2621 → 2661 | Δ40,315 | 2606 → 2665 | 2318 → 2162 | 2147 → 2162 |
| AreaSettings | 2621 → 2661 | Δ7,948 | 2606 → 2665 | 2318 → 2162 | 2147 → 2162 |
| Reachability | 2618 → 2653 | 1975 → 1961 | 3148 → 3142 | 2838 → 2745 | 2727 → 2745 |
| Nodes | 6639 → 6617 | 6197 → 6238 | 9238 → 9305 | 8155 → 7406 | 7300 → 7406 |
| Portals | = | = | = | 37 → 8 | 38 → 8 |
| PortalIndex | = | = | = | 72 → 14 | 74 → 14 |
| Clusters | 2 → 4 | 3 → 2 | Δ3 | 8 → 7 | Δ24 |

### Jump pad-ы на q3dm17

На идентичной геометрии C старый Rust-botlib создал 46 переходов через jump pad, а C — 32. Путь быстрого горизонтального запуска в C и ioq3 продолжается до отсоединения областей триггера. Следующий пересекающийся триггер видит эти области как связанные с той же временной сущностью. Rust сразу отсоединял области при каждом запросе. Теперь он запоминает занятые области на время прохода. Проверены все 13 пар триггер/цель. Полная перестройка BSP даёт 32 перехода на 2,661 областях в каждом компиляторе.

Для q3dm17 полные файлы C и Rust имеют размер 1,553,068 байт. Для этого сравнения потребовались ещё два исправления во фронтенде:

* Первым отличающимся брашем кривой оказался браш 887. BSPC линкует cm_patch.c со своими l_math.c и l_poly.c и опускает заднюю плоскость. Генератор патчей времени выполнения раньше передавал компилятору скосы (bevels), округлённые по правилам игры. Теперь общий генератор принимает векторные операции и операции с winding компилятора, сохраняя значения движка по умолчанию. После этого все 1,241 входных браша совпали по индексам плоскостей, флагам и размерам winding.
* У грани 3038 было одно лишнее замыкающее ребро. `AAS_GetEdge` ищет обе координаты отдельно для каждого ребра. Вершина, вставленная в грань позже, может вытеснить более раннее совпадение в пределах epsilon. C использует это более новое совпадение даже для замыкающей точки. Кэширование одного индекса на точку многоугольника давало лишнее ребро и сдвигало номера следующих рёбер.

### Сравнение стадий на rq3dm3

Упорядоченный вход разбиения совпал с C побайтно до гравитационного разбиения. Счётчики здесь не включают сентинельные область и грань. Первое объединение граней соответствует входу в разбиение.

| Стадия | Старый Rust: областей / граней | C и исправленный Rust: областей / граней |
|---|---:|---:|
| Создание областей из дерева порталов | 10696 / 70137 | 10696 / 70137 |
| Первое объединение граней | 10696 / 64828 | 10696 / 64828 |
| Гравитационное разбиение и второе объединение граней | 18986 / 99301 | 18989 / 99316 |
| Объединение областей | 12392 / 90690 | 12394 / 90703 |
| Переворот и объединение граней | 12392 / 74223 | 12394 / 74225 |
| Объединение граней по плоскости и сплавление рёбер | 12392 / 73855 | 12394 / 73859 |
| Отбрасывание крошечных граней | 12392 / 73161 | 12394 / 73170 |
| Сериализованные области / грани | 12393 / 73162 | 12395 / 73171 |

* `AAS_FindBestAreaSplitPlane` оценивает нормаль после привязки (snap). `FindFloatPlane` в C изменяет свой аргумент-нормаль и принимает расстояние по значению. Он повторно ищет выигравшие коэффициенты после оценки всех кандидатов. При разбиении 5328, область 21348, более поздний кандидат добавил более новую эквивалентную плоскость. Кэшированная плоскость имела номер 71376, а поиск в C вернул 119446.
* `AAS_SplitFace` отбрасывает крошечные фрагменты в релизной сборке эталона, потому что qbsp.h определяет DEBUG. Первоначальное разбиение в Rust сохраняло четыре лишние грани, даже когда плоскости разбиения совпадали.
* Winding, трассы AAS и векторы reachability используют округление слитного умножения-сложения (contracted multiply-add) clang для arm64. Одно лишь совпадение интерполяции трассы устраняет оставшиеся 32 и 84 отличающихся байта reachability на rq3dm1 и rq3dm2.
* Во время скольжения `AAS_PredictClientMovement` передаёт скорость и как вход, и как приёмник в макрос `VectorMA`. Каждое присваивание компоненты заново вычисляет скалярное произведение, учитывая предыдущие записи компонент. Вычисление скаляра один раз меняло места приземления на склонах. После этого изолированный прогон reachability на rq3dm3 воспроизвёл AAS из C побайтно.

### Порталы кластеров q3ctf1

| Геометрия | Кластеризация | Записей порталов | Записей кластеров |
|---|---|---:|---:|
| Перестроенный BSP, диагностический C | GPL по умолчанию | 8 | 7 |
| Тот же перестроенный BSP, диагностический C | Заливка через грани | 39 | 7 |
| Оригинальный неочищенный pak0, перекластеризация C | GPL по умолчанию | 8 | 7 |
| Тот же pak0, перекластеризация C | Заливка через грани | 37 | 8 |
| Поставляемый pak0 | Как распространяется | 37 | 8 |
| Поставляемое переопределение pak4 | Как распространяется | 38 | 7 |

Единственным изменением кластеризации в диагностической сборке была установка file-scope-переменной `nofaceflood` в false в be_aas_cluster.c. Запуск C bspc `-cluster` на копии AAS из pak0 затем воспроизвёл **весь файл pak0**. И исходники GPL, и ioq3 инициализируют этот флаг значением true. Rust сохраняет это значение по умолчанию. Два retail-архива содержат разные графы областей для одного и того же BSP. В pak4 опущена геометрия граней, что не позволяет провести тот же эксперимент с заливкой через грани на этом файле. Стандартные проверки ошибок C отлавливают повторяющуюся плоскость разбиения на пути предков. Увеличение лимита массива оставило бы это условие нетронутым.

Запустите `/usr/bin/python3 crates/q3-map/src/aas/check_retail_clusters.py`, чтобы повторить две проверки кластеризации pak0. Скрипт перелинковывает по одному изменённому объектному файлу C на каждый диагностический бинарник во временном каталоге внутри target, проверяет исходные байты pak0 и сравнивает свежие файлы C и Rust на трёх картах, на которых стандартный C аварийно завершается. Различия в поставляемых данных в таблице даны относительно установленных retail-графов. Оригинальный retail-компилятор карт, его флаги и история обработки геометрии недоступны. Результат с заливкой через грани изолирует кластеризацию на исходном графе, не приписывая ей все различия в исходной retail-геометрии.

### Маршрутизация и оставшиеся различия

Релизный дифференциальный тест сэмплирует 256 пар областей на карту, включая недостижимые пары. Четыре стандартные сборки C совпали с Rust по всем сэмплированным решениям о reachability и временам пути. На остальных трёх целевых картах полный AAS совпал с диагностической сборкой C. Следующая таблица сравнивает Rust с самым старшим установленным retail-AAS, а также фиксирует дополнительный контроль на q3tourney2.

| Карта | Эталон | Совпадение reachability / 256 | Совпадение времени пути / 256 |
|---|---|---:|---:|
| q3dm17 | retail | 248 | 119 |
| q3dm1 | retail | 246 | 75 |
| q3dm6 | retail | 248 | 51 |
| q3ctf1 | retail pak4 | 252 | 136 |
| q3tourney2 | стандартный C | 256 | 250 |
| q3tourney2 | retail | 231 | 66 |

Дополнительный контроль q3tourney2 содержит 1,812 областей и 2,825 reachability в обеих новых компиляциях. Rust сохраняет 10,801 граней против 10,802 в стандартном C, на две вершины меньше, на три ребра меньше и на шесть плоскостей меньше. Первое геометрическое расхождение на этой дополнительной карте по-прежнему не локализовано. На rq3dm3 релизный прогон занял 40.234 с в Rust и 43.064 с в C при одновременно идущих тестах workspace. Это единичные наблюдения.

## Инвентарь функций C

Запустите `/usr/bin/python3 crates/q3-map/src/aas/check_inventory.py` из корня репозитория. Аудит нашёл 681 различное имя функции в 47 файлах C, из них 209 имён в doc-комментариях Rust и 472 в инвентаре ниже. Проверяющий скрипт сканирует определения функций в каждом GPL-файле bspc на C, включая платформенные варианты. Он проверяет имена в doc-комментариях Rust и явные исключения ниже. Несколько реализаций одного имени используют одну запись. Комментарии и строки в C исключены.

| Файл C | Причина, по которой следующие функции не имеют отдельной реализации на Rust в aas/ | Функции |
|---|---|---|
| aas_cfg.c | Форматирование использует средства форматирования Rust. | `va` |
| aas_create.c | Диагностические проверки и отчёты по областям/граням, либо временное выделение/освобождение памяти в C, заменённое владеющими векторами. | `AAS_CheckArea`, `AAS_CheckAreaSharedFaces`, `AAS_CheckAreaWindingPlanes`, `AAS_CheckFaceWindingPlane`, `AAS_CheckSharedFaces`, `AAS_FlipAreaFaces`, `AAS_FreeTmpAAS`, `AAS_FreeTmpArea`, `AAS_FreeTmpNode`, `AAS_PrintNumGroundFaces` |
| aas_file.c | Автономная загрузка/просмотр AAS, либо сериализация, общая с q3-botlib. | `AAS_DumpAASData`, `AAS_LoadAASFile`, `AAS_LoadAASLump`, `AAS_ShowNumReachabilities`, `AAS_ShowTotals` |
| aas_map.c | Единственный вызов AAS_FixMapBrush закомментирован; его вспомогательная функция AAS_AddMapBrushSide тоже не используется. | `AAS_AddMapBrushSide`, `AAS_FixMapBrush` |
| aas_store.c | Приватное определение размеров массивов в C, хеш-функции и альтернативный линейный поиск. Rust использует динамические массивы и ключи отображений. | `AAS_CountTmpNodes`, `AAS_FindPlane`, `AAS_FreeMaxAAS`, `AAS_HashEdge` |
| be_aas_bspc.c | Поддержка хоста, предоставляемая BotImport, выделением памяти в Rust и общим движком, включая отладочный вывод. | `AAS_ClearShownDebugLines`, `AAS_DebugLine`, `AAS_Error`, `BotImport_GetMemory`, `BotImport_Print`, `COM_Compress`, `Com_DPrintf`, `Com_Memcpy`, `Com_Memset`, `Sys_MilliSeconds` |
| brushbsp.c | Диагностика C, альтернативные реализации разбиения/построения и ручной учёт списков/аллокатора. | `BrushOutOfBounds`, `BuildTree_r`, `CheckBrushLists`, `CountBrushList`, `DrawBrushList`, `FindBrushInTree`, `FreeBrush`, `FreeBrushList`, `IncreaseNodeCounter`, `NodeListSize`, `PointInLeaf`, `PrintBrush`, `PrintContents`, `QuickTestBrushToPlanenum`, `ResetBrushBSP`, `WindingIsHuge`, `WriteBrushList` |
| bspc.c | Драйвер пакетной/многокомандной обработки находится вне единой точки входа BSP-в-AAS. | `CreateAASFilesForAllBSPFiles` |
| csg.c | Альтернативное CSG/объединение брашей, отсечение для других режимов преобразования или поддержка рабочих списков. | `BSPBrushWindings`, `CheckBSPBrush`, `ClipBrushToBox`, `IntersectBrush`, `IntersectionContents`, `MergeBrushes`, `OptimizedBrushList`, `SplitBrush2`, `TryMergeBrushes` |
| faces.c | Выдача и вывод многоугольников BSP/PRT для других режимов компилятора. | `AllocFace`, `EmitFaceVertexes`, `EmitVertexes_r`, `FaceFromPortal`, `FaceFromSuperverts`, `FindEdgeVerts`, `FixEdges_r`, `FixFaceEdges`, `FixTjuncs`, `FreeFace`, `GetEdge2`, `GetVertexnum`, `HashVec`, `MakeFaces`, `MakeFaces_r`, `MergeNodeFaces`, `NewFaceFromFace`, `SubdivideFace`, `SubdivideNodeFaces`, `TestEdge`, `TryMerge` |
| gldraw.c | GL-визуализация или её безголовые заглушки. | `DrawAuxWinding`, `DrawWinding`, `Draw_ClearWindow`, `Draw_SetBlack`, `Draw_SetGrey`, `Draw_SetRed`, `GLS_BeginScene`, `GLS_EndScene`, `GLS_Winding`, `InitWindow` |
| glfile.c | GL-визуализация или её безголовые заглушки. | `OutputPortal`, `OutputWinding`, `PortalVisibleSides`, `WriteGLView`, `WriteGLView_r` |
| l_bsp_ent.c | Редактирование/печать сущностей для вывода карты, либо общие средства доступа к сущностям BSP. | `PrintEntity`, `SetKeyValue` |
| l_bsp_hl.c | Загрузчик/конвертер для другого игрового формата. | `ArrayUsage`, `FastChecksum`, `GlobUsage`, `HL_AddLump`, `HL_AllocMaxBSP`, `HL_CompressVis`, `HL_CopyLump`, `HL_DecompressVis`, `HL_FreeMaxBSP`, `HL_LoadBSPFile`, `HL_ParseEntities`, `HL_PrintBSPFileSizes`, `HL_SwapBSPFile`, `HL_UnparseEntities`, `HL_WriteBSPFile` |
| l_bsp_q1.c | Загрузчик/конвертер для другого игрового формата. | `Q1_AddLump`, `Q1_AllocMaxBSP`, `Q1_CopyLump`, `Q1_FreeMaxBSP`, `Q1_LoadBSPFile`, `Q1_ParseEntities`, `Q1_PrintBSPFileSizes`, `Q1_SwapBSPFile`, `Q1_UnparseEntities`, `Q1_WriteBSPFile` |
| l_bsp_q2.c | Загрузчик/конвертер для другого игрового формата. | `InsideFace`, `InsideWinding`, `Q2_AddLump`, `Q2_AllocMaxBSP`, `Q2_BrushSideWinding`, `Q2_CompressVis`, `Q2_CopyLump`, `Q2_DecompressVis`, `Q2_FaceOnWinding`, `Q2_FixTextureReferences`, `Q2_FreeMaxBSP`, `Q2_HintSkipBrush`, `Q2_LoadBSPFile`, `Q2_LoadBSPFileTexinfo`, `Q2_ParseEntities`, `Q2_PrintBSPFileSizes`, `Q2_SwapBSPFile`, `Q2_UnparseEntities`, `Q2_WriteBSPFile` |
| l_bsp_q3.c | Запись BSP, диагностика, необязательные загрузчики и ручное выделение памяти под блоки (lump). | `CountTriangles`, `Q3_AddLump`, `Q3_FreeMaxBSP`, `Q3_PlaneFromPoints`, `Q3_PrintBSPFileSizes`, `Q3_SwapBlock`, `Q3_UnparseEntities`, `Q3_WriteBSPFile` |
| l_bsp_sin.c | Загрузчик/конвертер для другого игрового формата. | `FreeValueKeys`, `Sin_AddLump`, `Sin_AllocMaxBSP`, `Sin_BrushSideWinding`, `Sin_CompressVis`, `Sin_CopyLump`, `Sin_DecompressVis`, `Sin_FaceOnWinding`, `Sin_FixTextureReferences`, `Sin_FreeMaxBSP`, `Sin_HintSkipBrush`, `Sin_LoadBSPFile`, `Sin_LoadBSPFileTexinfo`, `Sin_ParseEntities`, `Sin_PrintBSPFileSizes`, `Sin_SwapBSPFile`, `Sin_UnparseEntities`, `Sin_WriteBSPFile` |
| l_cmd.c | Поддержка путей/файлов, порядка байт, ошибок и консоли использует std Rust или общую основу инструментов. Автономные служебные API C опущены. | `BigFloat`, `BigLong`, `BigShort`, `BigUnsigned`, `BigUnsignedShort`, `COM_Parse`, `CRC_Init`, `CRC_ProcessByte`, `CRC_Value`, `CheckParm`, `Com_Error`, `Com_Printf`, `CreatePath`, `DefaultExtension`, `DefaultPath`, `Error`, `ExpandArg`, `ExpandPath`, `ExpandPathAndArchive`, `ExpandWildcards`, `ExtractFileBase`, `ExtractFileExtension`, `ExtractFilePath`, `FS_FOpenFileRead`, `FS_FreeFile`, `FS_ReadFileAndCache`, `FileExists`, `FileTime`, `I_FloatTime`, `LittleFloat`, `LittleLong`, `LittleShort`, `LittleUnsigned`, `LittleUnsignedShort`, `LoadFile`, `ParseHex`, `ParseNum`, `QCopyFile`, `Q_filelength`, `Q_getwd`, `Q_mkdir`, `Q_strcasecmp`, `Q_stricmp`, `Q_strncasecmp`, `Q_strncpyz`, `SafeOpenRead`, `SafeOpenWrite`, `SafeRead`, `SafeWrite`, `SaveFile`, `SetProgramHandle`, `SetQdirFromPath`, `StripExtension`, `StripFilename`, `TryLoadFile`, `Warning`, `copystring`, `qprintf`, `strlower`, `strupr` |
| l_log.c | Форматирование файла журнала компилятора и глобальный жизненный цикл логирования. | `Log_Close`, `Log_FileStruct`, `Log_Flush`, `Log_Open`, `Log_Print`, `Log_Shutdown`, `Log_UnifyEndOfLine`, `Log_Write`, `Log_WriteTimeStamped` |
| l_math.c | Общая математическая библиотека, операции Vec3 или вспомогательные функции, не используемые компилятором Q3. | `AddPointToBounds`, `AngleVectors`, `AxisClear`, `ClearBounds`, `ColorNormalize`, `Q_rint`, `R_ConcatRotations`, `RadiusFromBounds`, `VectorCompare`, `VectorInverse`, `VectorLength`, `VectorLengthSquared`, `VectorNormalize2`, `_DotProduct`, `_VectorAdd`, `_VectorCopy`, `_VectorMA`, `_VectorScale`, `_VectorSubtract` |
| l_mem.c | Управление кучей/hunk/zone в C и диагностика выделения памяти. Рабочим хранилищем владеет Rust. | `BlockFromPointer`, `DumpMemory`, `FreeMemory`, `GetClearedHunkMemory`, `GetClearedMemory`, `GetHunkMemory`, `GetMemory`, `Hunk_Alloc`, `Hunk_ClearHigh`, `LinkMemoryBlock`, `MemoryByteSize`, `MemorySize`, `PrintMemoryLabels`, `PrintMemorySize`, `PrintUsedMemorySize`, `TotalAllocatedMemory`, `UnlinkMemoryBlock`, `Z_Free`, `Z_Malloc` |
| l_poly.c | Общие операции polylib, учёт выделений памяти и диагностическая печать. | `ActiveWindings`, `AllocWinding`, `CheckWinding`, `ChopWinding`, `FreeWinding`, `ResetWindings`, `WindingErrorString`, `WindingMemory`, `WindingOnPlaneSide`, `WindingPeakMemory`, `WindingPlane`, `WindingsNonConvex`, `pw` |
| l_qfiles.c | Поддержка файлов/PK3 использует читатель архивов движка и стандартную файловую систему. Определение устаревших PAK/форматов находится вне пути ввода Q3. | `FindQuakeFilesInPak`, `QuakeFileExtensionType`, `QuakeFileType`, `QuakeFileTypeExtension`, `StringContains` |
| l_threads.c | Жизненный цикл потоков, диспетчеризация и синхронизация используют общий Threads и средства синхронизации Rust. | `AddThread`, `GetNumThreads`, `GetThreadWork`, `RemoveThread`, `RunThreadsOnIndividual`, `ThreadSemaphoreIncrease`, `ThreadSemaphoreWait`, `ThreadSetupLock`, `ThreadSetupSemaphore`, `ThreadShutdownLock`, `ThreadShutdownSemaphore`, `ThreadWorkerFunction` |
| l_utils.c | Устаревшие адаптеры поиска файлов/платформы, операции с путями и общая математика. | `ConvertPath`, `FindFileInPak`, `FindQuakeFile`, `FindQuakeFile2`, `Vector2Angles` |
| map.c | Вывод и редактирование исходника карты, диагностика или геометрические примитивы, предоставляемые общими модулями. | `GetAreaPortalBrush`, `MakeBrushWindings`, `MarkBrushBevels`, `PlaneFromPoints`, `PlaneSignBits`, `PrintMapInfo`, `WriteMapBrush`, `WriteMapFile`, `WriteMapFileSafe`, `WriteOriginBrush` |
| map_hl.c | Загрузчик/конвертер для другого игрового формата. | `HL_BSPBrushToMapBrush`, `HL_CreateBrushesFromBSP`, `HL_CreateBrushes_r`, `HL_CreateMapBrushes`, `HL_FaceOnWinding`, `HL_FixContentsTextures`, `HL_LoadMapFromBSP`, `HL_MergeBrushes`, `HL_ResetMapLoading`, `HL_SolidTree_r`, `HL_SplitBrush`, `HL_SplitBrushWithFace`, `HL_TextureBrushes`, `HL_TextureContents` |
| map_q1.c | Загрузчик/конвертер для другого игрового формата. | `Q1_BSPBrushToMapBrush`, `Q1_CreateBrushesFromBSP`, `Q1_CreateBrushes_r`, `Q1_CreateMapBrushes`, `Q1_FaceArea`, `Q1_FaceOnWinding`, `Q1_FacePlane`, `Q1_FixContentsTextures`, `Q1_LoadMapFromBSP`, `Q1_MergeBrushes`, `Q1_PointInLeaf`, `Q1_ResetMapLoading`, `Q1_SolidTree_r`, `Q1_SplitBrush`, `Q1_SplitBrushWithFace`, `Q1_TextureBrushes`, `Q1_TextureContents` |
| map_q2.c | Загрузчик/конвертер для другого игрового формата. | `DPlanes2MapPlanes`, `MakeAreaPortalBrush`, `MarkVisibleBrushSides`, `Q2_BSPBrushToMapBrush`, `Q2_BrushContents`, `Q2_CreateMapTexinfo`, `Q2_InitNodeStack`, `Q2_LoadMapFile`, `Q2_LoadMapFromBSP`, `Q2_MoveBrushesToWorld`, `Q2_ParseBSPBrushes`, `Q2_ParseBSPEntity`, `Q2_ParseBrush`, `Q2_ParseMapEntity`, `Q2_PopNodeStack`, `Q2_PushNodeStack`, `Q2_ResetMapLoading`, `Q2_SetBrushModelNumbers`, `Q2_SetLeafBrushesModelNumbers`, `TestExpandBrushes` |
| map_q3.c | Массовый импорт плоскостей отключён в Q3_LoadMapFromBSP; оба компилятора интернируют плоскости по мере обхода брашей. | `Q3_DPlanes2MapPlanes` |
| map_sin.c | Загрузчик/конвертер для другого игрового формата. | `Sin_BSPBrushToMapBrush`, `Sin_BrushContents`, `Sin_CreateMapTexinfo`, `Sin_InitNodeStack`, `Sin_LoadMapFromBSP`, `Sin_ParseBSPBrushes`, `Sin_ParseBSPEntity`, `Sin_PopNodeStack`, `Sin_PushNodeStack`, `Sin_ResetMapLoading`, `Sin_SetBrushModelNumbers`, `Sin_SetLeafBrushesModelNumbers` |
| nodraw.c | GL-визуализация или её безголовые заглушки. | `Draw_ClearWindow`, `GLS_BeginScene`, `GLS_EndScene`, `GLS_Winding` |
| portals.c | Вывод VIS/area-файлов, диагностика и альтернативная рекурсивная заливка. | `CalcNodeBounds`, `ClusterContents`, `FindAreas_r`, `FindPortalSide`, `FloodAreas`, `FloodAreas_r`, `FloodPortals_r`, `FreePortal`, `MarkVisibleSides`, `MarkVisibleSides_r`, `Portal_VisFlood`, `PrintPortal`, `SetAreaPortalAreas_r`, `VisibleContents` |
| prtfile.c | Выдача и вывод многоугольников BSP/PRT для других режимов компилятора. | `CreateVisPortals_r`, `FillLeafNumbers_r`, `FinishVisPortals2_r`, `FinishVisPortals_r`, `NumberLeafs_r`, `SaveClusters_r`, `WriteFloat2`, `WritePortalFile`, `WritePortalFile_r` |
| tetrahedron.c | Экспериментальное тетраэдральное разбиение. | `TH_AASFaceVertex`, `TH_AASToTetrahedrons`, `TH_AASToTriangleMesh`, `TH_AddEdgeToHash`, `TH_AddEdgeUser`, `TH_AddPlaneToHash`, `TH_AddTriangleToHash`, `TH_AddTriangleToList`, `TH_AddVertexToHash`, `TH_Colinear`, `TH_CreateAASFaceTriangles`, `TH_CreateEdge`, `TH_CreateFloatPlane`, `TH_CreateTetrahedron`, `TH_CreateTriangle`, `TH_CreateTrianglePlanes`, `TH_CreateVertex`, `TH_FaceCenter`, `TH_FindEdge`, `TH_FindFloatPlane`, `TH_FindOrCreateEdge`, `TH_FindOrCreateVertex`, `TH_FindTetrahedron1`, `TH_FindTetrahedron2`, `TH_FindTriangle`, `TH_FindVertex`, `TH_FreeMaxTH`, `TH_FreeTriangleEdges`, `TH_HashVec`, `TH_InitMaxTH`, `TH_IntersectTrianglePlanes`, `TH_OutsideBoundingBox`, `TH_PlaneEqual`, `TH_PlaneFromPoints`, `TH_PlaneSignBits`, `TH_PlaneTypeForNormal`, `TH_RemoveEdgeUser`, `TH_RemoveTriangleFromList`, `TH_SnapPlane`, `TH_SnapVector`, `TH_TetrahedralDecomposition`, `TH_TetrahedronVolume`, `TH_TriangleArea`, `TH_TryEdge`, `TH_TryTriangle` |
| textures.c | Восстановление текстур брашей для вывода MAP. | `FindMiptex`, `TexinfoForBrushTexture`, `TextureAxisFromPlane` |
| tree.c | Ручное освобождение дерева и порталов, диагностическая печать или поиск точки обходом дерева. | `NodeForPoint`, `Tree_Free`, `Tree_FreePortals_r`, `Tree_Free_r`, `Tree_Print_r` |
| writebsp.c | Выдача и вывод многоугольников BSP/PRT для других режимов компилятора. | `BeginBSPFile`, `BeginModel`, `EmitBrushes`, `EmitDrawNode_r`, `EmitFace`, `EmitLeaf`, `EmitMarkFace`, `EmitPlanes`, `EndBSPFile`, `EndModel`, `SetLightStyles`, `SetModelNumbers`, `WriteBSP` |
