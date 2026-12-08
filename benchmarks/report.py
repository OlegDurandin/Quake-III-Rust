# -*- coding: utf-8 -*-
"""Generate BENCHMARKS.md from a single independent run, preserving failed cells."""
from collections import defaultdict
from pathlib import Path
import csv, json, os, re, statistics as st, subprocess as sp
root=Path(__file__).resolve().parents[1]
raw=Path(os.environ['Q3_BENCH_RUN'])
env=json.loads((raw/'environment.json').read_text())
rows=sorted((json.loads(p.read_text()) for p in raw.glob('*.json') if p.name!='environment.json' and not p.name.startswith('shipped-')),key=lambda r:(r['case'],r['engine'],r['trial']))
groups=defaultdict(list)
for r in rows:
    if 'game_ms' in r:r['sum_ms']=r['game_ms']+r['bot_ms']
    groups[r['case'],r['engine']].append(r)
micro=defaultdict(list)
for d in sorted(raw.glob('micro-*/ok')):
    for p in d.parent.glob('*/*/new/estimates.json'):
        name,engine=p.parts[-4:-2]
        micro[name,engine].append(json.loads(p.read_text())['median']['point_estimate'])
def fmt(v,precision=2):
    if not v:return '—'
    f=lambda x:f'{x:.{precision}f}'
    return f'{f(st.median(v))} [{f(min(v))}–{f(max(v))}]'
def values(name,engine,key):
    return [r[key] for r in groups[name,engine] if key in r]
def table(head,body):
    return '\n'.join(['| '+' | '.join(head)+' |','|'+'|'.join(['---']*len(head))+'|']+['| '+' | '.join(str(x) for x in row)+' |' for row in body])
def records(prefix,metrics):
    body=[]
    for (name,engine),rs in sorted(groups.items()):
        if not name.startswith(prefix):continue
        body.append([name[len(prefix):],engine,f'{len(values(name,engine,metrics[0]))}/{len(rs)}',*[fmt(values(name,engine,k),1 if k in ['FPS','low1','low01','rss_MiB'] else 3) for k in metrics]])
    return body
render=['FPS','low1','low01','worst_ms','rss_MiB']
hardware=env['macOS'].split('ProductVersion:')[-1].splitlines()[0].strip()
pairs=['C','Rust']
fast=[]
for (name,engine),v in sorted(micro.items()):
    if engine=='C' and micro.get((name,'Rust')):fast.append((name,st.median(micro[name,'Rust'])/st.median(v)))
if len(groups) != 72 or any({r['trial'] for r in runs} != set(range(1,11)) for runs in groups.values()):
    raise ValueError('The engine matrix needs ten recorded outcomes for each of its 72 cells')
for demo in ['four','q3dm6','q3ctf2']:
    counts = {r['frames'] for r in rows if r['case'].split('-')[1] == demo and 'frames' in r}
    if len(counts) != 1:
        raise ValueError(f'Unmatched active frames for {demo}: {counts}')
if len(micro) != 18 or any(len(samples) != 10 for samples in micro.values()):
    raise ValueError('Missing Criterion estimates: nine paired workloads require ten sessions')
def comparison(case, metric):
    return st.median(values(case,'Rust',metric)) / st.median(values(case,'C',metric))
native_ratios = [comparison(f'server-{m}-8-0','sum_ms') for m in ['q3dm17','q3dm6','q3ctf1']]
vm_ratios = [comparison(f'server-{m}-8-2','sum_ms') for m in ['q3dm17','q3dm6','q3ctf1']]
native_cg = [comparison('cgame-'+demo,'cgame_ms') for demo in ['four','q3dm6','q3ctf2']]
load_ratios = [comparison('load-'+m,'first_frame_ms') for m in ['q3dm17','q3dm6','q3ctf1']]
fastest, slowest = min(fast, key=lambda x:x[1]), max(fast,key=lambda x:x[1])
def span(ratios):
    return f'{min(ratios):.2f}–{max(ratios):.2f}×'
score_rows=[]
for vm in [0,2]:
    for engine in ['C','Rust']:
        vectors=[]
        for log in sorted(raw.glob(f'server-q3dm17-8-{vm}-{engine}-*.log')):
            blocks=log.read_text(errors='replace').split('map: q3dm17\n')
            if len(blocks)<3:
                continue
            vector=re.findall(r'^\s*\d+\s+(-?\d+)\s+\d+\s+\S+.*\bbot\b',blocks[-1],re.M)
            if len(vector)==8:
                vectors.append(', '.join(vector))
        score_rows.append([vm,engine,len(vectors),len(set(vectors)),vectors[0] if vectors else '—'])
data=raw/'aggregates.csv'
with data.open('w') as f:
    wr=csv.writer(f);wr.writerow(['case','engine','metric','median','min','max','n'])
    for (name,engine),rs in sorted(groups.items()):
        for metric in render+['sum_ms','game_ms','bot_ms','cgame_ms','first_frame_ms','cm_ms','world_ms','init_ms','resource_ms']:
            v=values(name,engine,metric)
            if v:wr.writerow([name,engine,metric,st.median(v),min(v),max(v),len(v)])
    for (name,engine),v in sorted(micro.items()):
        if v:wr.writerow(['micro-'+name,engine,'ns',st.median(v),min(v),max(v),len(v)])
if micro:
    sp.run(['Rscript',root/'benchmarks/plots.R',data,root/'benchmarks'],check=True)
def source_version():
    return sp.check_output(['git','-C',str(Path(os.environ.get('Q3_C_BUILD',root/'../Quake-III-Arena/build')).resolve().parent),'rev-parse','--short','HEAD'],text=True).strip()
def four(engine):
    v=values('render-four-1280x960-0',engine,'FPS')
    return f'{st.median(v):.1f}' if v else '—'
text=f'''# Quake III Arena на Apple Silicon · C и Rust

На одном и том же retail cgame.qvm медианный FPS `four` в окне 1280×960 составил **{four('C')} у C и {four('Rust')} у Rust**. Измеряется весь клиент, включая интерпретатор и драйвер. В сцене с 32 ботами штатный пул игровых данных qagame ограничивает сравнение. В матрице {len(rows)} запусков движков, из них {sum("rss_MiB" in row for row in rows)} прошли измерительное окно. Все зарегистрированные отказы пришлись на набор 32 ботов.

Время двух серверных экспортов Rust / C при восьми ботах — **{span(native_ratios)}** для нативных модулей и **{span(vm_ratios)}** для двух интерпретаторов одного QVM. У нативного cgame диапазон по трём демо — {span(native_cg)}, у запуска до первого кадра карты — {span(load_ratios)}. Значение ниже единицы означает, что на эту работу Rust затратил меньше времени. Среди микронагрузок лучшие относительные результаты Rust у `{fastest[0]}` ({fastest[1]:.2f}×), худшие — у `{slowest[0]}` ({slowest[1]:.2f}×).

## Воспроизведение

Из корня проекта выполните `bash benchmarks/run.sh` на Mac с активным Retina-дисплеем 2×, подключённым питанием и без фоновых сборок. Требуются Cargo, Apple clang, CMake-объекты соседней release-сборки, системный Python 3 и Rscript для графиков. Для первой сборки Criterion нужны зависимости Cargo из кэша или доступ к реестру. `Q3_C_BUILD` указывает на каталог CMake build с baseq3/pak*.pk3. Ожидается дерево code рядом с этим каталогом. Базовый коммит Rust для приведённой серии — `{(raw/"provenance.txt").read_text().splitlines()[0].split()[-1][:7] if (raw/"provenance.txt").exists() else "см. build.log"}`. Изменённые рабочие файлы на момент сборки перечислены в provenance.txt. Стенд использует временные профили и не копирует PK3 в артефакты. Сырые журналы, JSON отдельных запусков и CSV агрегатов находятся в [каталоге этой серии]({os.path.relpath(raw,root)}). Для возобновления на тех же исходниках и оборудовании задайте `Q3_BENCH_RUN` равным абсолютному пути этой серии. По умолчанию создаётся новый каталог.

{env['cpu']}, {env['model']}, macOS {hardware}, arm64. {env['rustc'].splitlines()[0]}. {env['clang'].splitlines()[0]}. C-сборка {source_version()}, release с оптимизацией -O3, Rust workspace release. Скрипт проверяет AC перед запуском. Рабочие нагрузки идут последовательно, запуск C и Rust чередуется в обратном порядке в каждом втором повторе. Управление температурой и частотами оставлено macOS. Файловый кэш остаётся прогретым.

Числа в ячейках — медиана и [минимум–максимум] по независимым процессам. `n` — завершённые и предпринятые запуски. Скрипт сохраняет ошибки отдельно и исключает их из статистики. Peak RSS берётся из `/usr/bin/time -l` как maximum resident set size, байты переведены в МиБ.

{(raw/'conditions.md').read_text().strip() if (raw/'conditions.md').exists() else ''}

## Штатный клиент baseq3

Команда `bash benchmarks/run.sh shipped` запускает отдельную серию на Apple Silicon. Для каждого демо и разрешения сравниваются штатный C, штатный Rust и Rust с принудительными `vm_cgame 2` и `vm_ui 2`. У двух штатных клиентов стенд оставляет `vm_*` без переопределений. Каждый старт получает пустой fs_homepath. Стенд проверяет журнал загрузки обоих модулей, разрешение, способ отправки геометрии и полное число кадров. Режимы чередуются внутри каждого из десяти повторов. Время измеряется между активными кадрами timedemo, включая рендерер и вывод в окно. Графические настройки и фиксированный шаг времени заданы стендом. Термин «штатный» относится к выбору игровых модулей. Для демо локальный сервер не запускается.

В каталоге запуска `shipped.csv` содержит медианы, минимум и максимум FPS, 1% low, 0,1% low, худшего кадра и пикового RSS. `shipped.md` содержит итоговую таблицу. [Результаты штатных клиентов](COMPARISON.md#штатный-клиент-baseq3).

## Клиент с retail cgame.qvm

Три демо, 50 мс игрового времени на кадр, `timedemo 1`, `r_picmip 1`, `r_gamma 1`, `r_swapInterval 0`, стерео 22,05 кГц, UI и cgame в режиме 2. Разрешения — пиксели drawable, проверены по журналам **обоих** процессов. Последняя часть имени сценария — значение `r_primitives`. На этой сборке и дисплее 0 (автовыбор) и 2 (принудительно) дают single glDrawElements. Native Retina — {env['retina'][0]}×{env['retina'][1]}. Все случаи измерены в окне. При выключенной синхронизации SDL у C сообщает 60 Гц, оконный backend Rust сообщает 120 Гц. C использует SDL audio с кольцом на 32 768 сэмплов, Rust использует CoreAudio с кольцом на 16 384.

В обеих копиях запись монотонного времени привязана к инкременту timeDemoFrames. FPS — обратная величина среднего интервала. Для 1% и 0,1% low берётся обратная величина среднего среди самых медленных интервалов, их число округляется вверх. На коротком демо 0,1% может соответствовать всего одному кадру. В обоих движках совпало число меток активных кадров — 1 260 на four и по 357 на q3dm6 и q3ctf2. Пики RSS включают загрузку. Различия отдельных выбросов чувствительны к планировщику, драйверу и активности окон.

{table(['Демо · пиксели · режим','Движок','n','FPS','1% low','0,1% low','Худший, мс','RSS, МиБ'],records('render-',render))}

![Средний FPS с диапазоном по запускам](benchmarks/render.png)

## Сервер, игровой модуль и интерпретатор

Первые 200 вызовов каждого экспорта после `status`, шаг сервера и входного игрового времени 50 мс, сид G_InitGame 1. Восемь персонажей одной последовательности повторяются до заданного числа ботов. При 32 ботах они входят группами по четыре, между группами четыре кадра. На CTF команда чередуется. Два статуса позволяют проверить число ботов в начале и конце окна. В первом повторе четырёх вариантов q3dm17 с восемью ботами сохранён только первый статус. Для всех этих запусков проверены восемь слотов перед окном и 200 измерений каждого экспорта. «Сумма» получена сложением средних по двум экспортам в каждом запуске. Каждый экспорт включает вызываемые им службы движка и BotLib.

Режим 0 использует встроенный модуль Rust или оригинальный нативный C-модуль. Список C-файлов берётся из q3asm, QVM-библиотека функций языка заменяется стандартной нативной libc. Для ABI Apple Silicon сборочный стенд переносит указатели нативных вызовов в слоты intptr_t и вызывает vmMain с фиксированными аргументами. Этот адаптер предназначен для измеряемых baseq3-модулей. Исходный .app не изменяется. Режим 2 с обеих сторон интерпретирует retail qagame.qvm. C собран с NO_VM_COMPILED, JIT в измерениях отсутствует. Один сценарий входа и одинаковый сид не гарантируют одинаковую траекторию ботов между нативной libc, QVM и нативным Rust.

{table(['Карта · боты · VM','Движок','n','G_RunFrame, мс','BotAIStartFrame, мс','Сумма, мс','RSS, МиБ'],records('server-',['game_ms','bot_ms','sum_ms','rss_MiB']))}

Контроль повторяемости на q3dm17 — счёт восьми слотов на втором status. Последовательность команд и сид воспроизводят результат внутри каждой конфигурации. Между движками игровая траектория уже различается, в том числе при одинаковом QVM. Поэтому в таблице измерена стоимость сценария с ботами, включая обработку различающихся игровых событий.

{table(['VM','Движок','Конечных статусов','Разных векторов счёта','Счёт в первом доступном статусе конца окна'],score_rows)}

Исходный G_Alloc выделяет память из фиксированных 256 КиБ. BotAISetupClient резервирует полное состояние каждого бота. При нехватке пула игра останавливает карту и процесс иногда завершается даже с кодом 0. Поэтому стенд проверяет статусы внутри игры. Все попытки с 32 ботами на нативном C и на retail QVM завершились до полного измерительного окна. Нативный Rust хранит состояния ботов в собственных структурах. Его успешный запуск с 32 ботами показывает отличие управления памятью. В 30 попытках нативного C последний запрос составлял 9 152 байта. В 60 попытках с QVM у двух движков последним был запрос на 9 088 байт. Пики памяти в прерванном матче исключены из таблицы.

Нативный C также выявил ошибку EasyClientName в более длинной предварительной партии. На q3dm17 после нескольких сотен кадров macOS остановила C в проверке перекрытия strcpy. Стек ведёт через BotChat_Death. Эта партия исключена из основной серии. [Разбор](SAFETY.md).

## Нативный cgame

Измерен CG_DRAW_ACTIVE_FRAME через C и Rust на одном демо с vm_cgame 0. Это время вызова cgame с его обращениями к движку, включая сборку сцены. Swap и ожидание остальных событий окна лежат вне вызова. Экспорты учитываются для активных кадров демо. Единица — мс на вызов.

{table(['Демо','Движок','n','CG_DRAW_ACTIVE_FRAME, мс'],records('cgame-',['cgame_ms']))}

## Загрузка карты

Каждый процесс запускается с новым профилем. Движок использует retail QVM. Первое время включает запуск процесса и построение первой сцены в состоянии CA_ACTIVE. Наблюдатель фиксирует получение метки по каналу вывода; ожидание физической развёртки дисплея в этот показатель не входит. Далее показаны первый CM_LoadMap, первый RE_LoadWorldMap, вызов CG_INIT и сумма вызовов регистрации моделей, скинов, шейдеров, шрифтов и звуков до возврата из него. Вложенные интервалы перекрываются.

{table(['Карта','Движок','n','Старт → кадр, мс','CM_LoadMap, мс','RE_LoadWorldMap, мс','CG_INIT, мс','Регистрация, мс'],records('load-',['first_frame_ms','cm_ms','world_ms','init_ms','resource_ms']))}

## Criterion и оригинальные C-функции

Каждый парный замер вызывает реализацию на одной и той же подготовленной рабочей нагрузке. В каждой из десяти независимых сессий Criterion берёт десять выборок; в таблице приведены медиана и разброс сессионных медиан. Время в наносекундах на **весь блок**. Названия содержат размер блока. Для независимого исследования доступны sample.json и estimates.json в каталогах micro-01…micro-10.

{table(['Нагрузка','C, нс','Rust, нс','Rust / C по времени'],[[n,fmt(micro[n,'C'],1),fmt(micro[n,'Rust'],1),f'{r:.2f}×'] for n,r in fast])}

![Относительное время парных микробенчмарков](benchmarks/micro.png)

* CM — 64 координаты на q3dm17, части карты и исходные данные загружены до таймера. Сверяется сумма долей попадания, округлённых до 0,0001, или масок содержимого.
* Delta — запись и чтение 64 состояний сущностей с изменёнными номером, кадром и координатой. Huffman — полный цикл адаптивного сжатия и восстановления 256 байт. Учитываются расходы публичного API обеих реализаций. C использует буфер вызывающей стороны и адреса узлов дерева, Rust размещает узлы и промежуточные байты в Vec и связывает узлы индексами. Отдельная стоимость аллокатора здесь не измерялась.
* JPEG и TGA — одинаковые файлы retail, уже в памяти. C получает байты через callback файловой системы; декодирование и выделение RGBA включены с обеих сторон. Имена выбранных текстур есть в micro-build.log. Для выбранного JPEG в Rust работает порт декодера IJG с вещественным IDCT. Библиотека jpeg-decoder обслуживает другие кодировки.
* Pmove — 32 команды по 16 мс в режиме noclip. Изолирован расчёт движения без столкновений. S_PaintChannels — 512 стереопар из raw-канала без активных пространственных источников. SV_BuildClientSnapshot — неподвижный клиент в загруженной q3dm17 с retail qagame.qvm. Перед измерением проверяется согласованность результатов, в том числе числа сущностей снапшота.

Источник расхождения в больших сценариях нельзя вывести только из итогового времени. В рендере выровнены GL-примитивы, но различаются оконный backend, интерпретатор cgame и обработка команд. Предыдущий профиль Rust-сервера относил 2 164 из 3 158 самостоятельных выборок к интерпретатору. В серверной паре с QVM одинаков байткод, различаются VM, обработчики системных вызовов и BotLib. В Rust также учитываются проверка границ VM и копирование сущностей на её границе. Каждая микронагрузка лучше локализует разницу, но не отделяет автоматически язык от выбора алгоритма, структуры памяти или параметров компилятора. [Профили и предыдущая серия](PERFORMANCE.md).
Несжатая BGRA TGA 256×256 преобразуется построчно в RGBA. При сборке снапшота Rust читает из памяти QVM поля видимости, сохраняет номера в локальном массиве и копирует состояние видимых сущностей в кольцевой буфер. [TGA](crates/q3-renderer/src/tr_image_tga.rs), [снапшот](crates/q3-server/src/snapshot.rs).
'''
(root/'BENCHMARKS.md').write_text(text)
