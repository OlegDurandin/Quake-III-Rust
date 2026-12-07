"""Generate the confirmed-finding register, with source locations in both trees."""
import csv
from collections import Counter
from pathlib import Path
from audit import body, candidates, out, rev, root
import subprocess

candidates()
rows = list(csv.DictReader((root/'benchmarks/findings.tsv').open(), delimiter='\t'))
source = subprocess.check_output(['git', '-C', root.parent/'Quake-III-Arena', 'rev-parse', rev], text=True).strip()
counts = Counter()
entries = []
for row in rows:
    path, name, rust, anchor, category, protection, description = row.values()
    line, _ = body(path, name)
    lines = (root/'crates'/rust).read_text().splitlines()
    matches = [(i, s.lstrip()) for i, s in enumerate(lines, 1) if anchor in s]
    if not matches:
        raise ValueError(f"{rust}: missing anchor {anchor!r}")
    definitions = [i for i, s in matches if s.startswith('/// `' + name + '`')]
    rust_line = definitions[0] if definitions else matches[0][0]
    c_link = f'https://github.com/id-Software/Quake-III-Arena/blob/{source}/code/{path}#L{line}'
    rs_link = f'crates/{rust}#L{rust_line}'
    entries.append((name, category, protection, description, f'[{path} · {name}]({c_link})', f'[{rust}]({rs_link})'))
    counts[category] += 1
with (out/'annotations.tsv').open() as f:
    markers = list(csv.DictReader(f, delimiter='\t'))
network = {'CG_ParseTeamInfo','CL_ServersResponsePacket','SV_WriteDownloadToClient','CL_NextDownload',
           'SV_ExecuteClientMessage','ArenaServers_Insert','Cmd_GameCommand_f','Cmd_Vote_f','Cmd_TeamVote_f',
           'CG_ServerCommand','SetLeader','CL_ParseSnapshot','CL_ParseDownload','SV_DirectConnect'}
assert network <= {entry[0] for entry in entries}
highlights = ['EasyClientName','G_Damage','PM_SlideMove','S_StartSound','LoadPCX','ParseShader','GetWavinfo','SND_malloc','BotFreeItemWeights','RB_CalcColorFromOneMinusEntity','S_UpdateBackgroundTrack','CG_ParseTeamInfo','SV_WriteDownloadToClient']
sections = ['# Что дал Rust для надёжности Quake III Arena', f'''
В реестре **{len(entries)} подтверждённых расхождений** между опубликованным C-исходником 1.32 и текущей реализацией Rust. Сильнее всего свидетельство для `EasyClientName` — отказ наблюдался в нативном C-матче на Apple Silicon, стек дошёл до проверки перекрытия в libc. Стек сохранён в [журнале пилотного запуска](target/bench/runs/mac-m2-pro/pilot-native-stack.txt). Для каждого пункта основание — сопоставление исходных функций. Частота отказов на пользовательских машинах по этим данным неизвестна.

## Как читать результаты

Поиск по комментариям всех Rust-крейтов дал {len(markers)} строк-кандидатов, из них {sum('ioq3 fix' in r['comment'].lower() for r in markers)} с подстрокой `ioq3 fix`. Маркер может описывать несколько изменений, повторять соседнюю запись или означать совместимость с новым форматом. В реестре единица счёта — конкретная ошибка функции. Разные ошибки одной функции имеют отдельные строки. Проверены {len(set((r["C file"], r["C function"]) for r in rows))} разных функций C. Числа описывают проверенный реестр и служат нижней границей для проекта. Аудит по пометкам не доказывает отсутствия других дефектов.

Сверка использует GPL-дерево `{source}`. Исходник можно открыть по ссылкам в таблице или командой `git -C ../Quake-III-Arena show {rev}:code/ПУТЬ`. Команда `/usr/bin/python3 benchmarks/crosswalk.py` сохраняет весь список кандидатов и указатель на возможные определения C в `target/bench/audit/`. Команда `/usr/bin/python3 benchmarks/safety_report.py` проверяет наличие каждой функции C и каждой ссылки в Rust в реестре и пересобирает этот документ. Автоматический поиск имени функции служит только для навигации.

## Результат по основному последствию

| Категория | Ошибок |
|---|---:|''']
sections.extend(f'| {name} | {n} |' for name,n in counts.most_common())
sections.append(f'| **Всего** | **{len(entries)}** |')
sections.append(f'\n| Происхождение входа (пересечение категорий) | Строк |\n|---|---:|\n| Прямой сетевой ввод | {sum(entry[0] in network for entry in entries)} |')
sections.append('''
Сетевое происхождение входа учитывается отдельно. Для нескольких строк реестра отмечена прямая связь с командами сервера или клиента, браузером серверов, загрузками и назначением капитана по командному голосованию. Эти строки отмечены словом «сеть» и уже учтены в основных категориях. Дефект декодера ресурса требует отдельного анализа того, как файл попал в VFS. Из проверки границ одного декодера нельзя вывести удалённое выполнение кода.

## Три разных механизма защиты

* Владение, инициализация и представление данных устраняют целый класс состояний. Безопасный Rust требует инициализации перед чтением, а ссылка имеет время жизни. Например, имя бота хранится в собственной строке, вектор скорости инициализируется, а массив ошибок LOD перемещается вместе с сеткой.
* Проверяемая индексация безопасного Rust прерывает выполнение при выходе за границу. Это защищает память, но паника всё равно может остановить игру. Возврат ошибки декодера, пропуск неверной сетевой команды или ограничение числа элементов требуют явной логики. `Option` представляет отсутствие клиента, а решение пропустить обновление статистики принимает код игры.
* Разрешения на выдачу файлов, прогресс цикла, выбор правильного индекса в пределах массива и арифметика требуют решения программиста. Переполнение обычного целого в стандартном release-профиле Rust может дать оборачивание. Исправления ioquake3 воспроизводимы и в C. У FFI, OpenGL и другого unsafe-кода свои требования к указателям и длинам.

## Тринадцать показательных случаев
''')
for name in highlights:
    _, cat, prot, desc, c, r = next(e for e in entries if e[0] == name)
    sections.append(f'* **{name}**. {desc} {c}, {r}.')
sections.append('''
## Реестр

| Оригинал GPL | Последствие | Механизм переноса | Ошибка и исправление | Rust |
|---|---|---|---|---|''')
for name,cat,prot,desc,c,r in entries:
    if name in network:
        cat += ' · сеть'
    sections.append(f'| {c} | {cat} | {prot} | {desc} | {r} |')
sections.append('''
## Границы сравнения

* Проверка отсеяла, например, предположение о переполнении в `SelectRandomFurthestSpawnPoint`. В оригинальном цикле количество ограничивается перед сдвигом. Похожая по имени `SelectRandomDeathmatchSpawnPoint` имеет отдельную реализацию и попала в реестр.
* Условия достижения различаются. Короткий блок для `wt1` опасен для прямого вызова, штатный кодировщик заранее дополняет блок. Аналогично не всякая ветка вспомогательной функции используется розничной игрой.
* В [серверной серии](BENCHMARKS.md) 32 бота исчерпали фиксированный пул qagame на C и на retail QVM у обоих движков. Это контролируемый отказ выделения памяти, а нативная Rust-игра хранит состояния ботов отдельно. Этот предел не входит в число повреждений памяти. Производительность успешных и прерванных матчей нельзя сравнивать.
''')
(root/'SAFETY.md').write_text('\n'.join(sections).strip()+'\n')
