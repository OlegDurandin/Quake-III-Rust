"""Summarize ten complete, interleaved shipped-client trials per display and demo."""
import csv
import json
import os
from pathlib import Path
from statistics import median


def summarize(directory):
    environment = json.loads((directory / 'environment.json').read_text())
    sizes = ['1280x960', '1920x1080', 'x'.join(map(str, environment['retina']))]
    arms = [('C', 'qvm'), ('Rust', 'qvm'), ('Rust', 'native')]
    metrics = ['FPS', 'low1', 'low01', 'worst_ms', 'rss_MiB']
    table = [
        '| Демо и размер | C QVM | Rust QVM | Rust штатный | FPS к C | FPS к Rust QVM |',
        '|---|---:|---:|---:|---:|---:|',
    ]
    before = directory / 'before'
    comparisons = []
    with (directory / 'shipped.csv').open('w', newline='') as output:
        csv_output = csv.writer(output)
        csv_output.writerow(['demo', 'size', 'engine', 'module', 'metric', 'median', 'min', 'max'])
        for demo in ['four', 'q3dm6', 'q3ctf2']:
            for size in sizes:
                cells = []
                fps = []
                for engine, mode in arms:
                    case = f'shipped-{demo}-{size}-{mode}'
                    rows = [json.loads((directory / f'{case}-{engine}-{rep:02d}.json').read_text())
                            for rep in range(1, 11)]
                    for rep, row in enumerate(rows, 1):
                        if (row['engine'], row['case'], row['module'], row['size'], row['trial']) != (
                                engine, case, mode, size, rep):
                            raise ValueError(f'Unexpected trial metadata: {case}, {engine}, {rep}')
                    values = {}
                    for metric in metrics:
                        trials = [r[metric] for r in rows]
                        values[metric] = median(trials)
                        csv_output.writerow([demo, size, engine, mode, metric,
                                             values[metric], min(trials), max(trials)])
                    fps.append(values['FPS'])
                    cells.append(f"{values['FPS']:.1f} / {values['low1']:.1f} / {values['worst_ms']:.2f}")
                table.append('| ' + ' | '.join([
                    f'{demo} · {size}', *cells, f'{100*(fps[2]/fps[0]-1):+.1f}%',
                    f'{100*(fps[2]/fps[1]-1):+.1f}%']) + ' |')
                if (before / 'binary.sha256').is_file():
                    rows = [json.loads((before / f'shipped-{demo}-{size}-native-Rust-{rep:02d}.json').read_text())
                            for rep in range(1, 11)]
                    old_fps, old_low, old_worst = [median(r[m] for r in rows) for m in ('FPS', 'low1', 'worst_ms')]
                    comparisons.append(
                        f'| {demo} · {size} | {old_fps:.1f} / {old_low:.1f} / {old_worst:.2f} | '
                        f'{cells[2]} | {cells[0]} | {100*(fps[2]/old_fps-1):+.1f}% |'
                    )
    report = 'В ячейках — FPS / 1% low FPS / худший кадр в мс. Все три числа — медианы десяти запусков.\n\n'
    if comparisons:
        table += ['', '| Демо и размер | Rust до | Rust после | C | Изменение FPS Rust |',
                  '|---|---:|---:|---:|---:|', *comparisons]
    (directory / 'shipped.md').write_text(report + '\n'.join(table) + '\n')


if __name__ == '__main__':
    summarize(Path(os.environ['Q3_BENCH_RUN']))
