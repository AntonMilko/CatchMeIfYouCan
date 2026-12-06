# ImportWorld: перенос и запуск пайплайна на другом компьютере

Инструкция относится к инструментам в этой рабочей копии проекта. Команды рассчитаны на Windows x64 и PowerShell. Все примеры, если не сказано иначе, выполняются из корня `CatchMeIfYouCan`, рядом с `.uproject`.

## 1. Что уже автоматизировано

| Этап | Для каких данных работает сейчас | Что делает |
| --- | --- | --- |
| Подготовка карт | Выбранные папки любых городов | Читает бинарные FBX, измеряет коробки, распознаёт примитивы, сохраняет точные повторы и кеш геометрии отдельно по каждой карте |
| Общее сравнение | Все элементы всех выбранных подготовленных карт | Собирает общий каталог и ищет точные и приблизительные совпадения; запускается отдельно |
| Экспорт зданий | Сейчас настроен под Санкт-Петербург | Совмещает участки, убирает физические дубли на перекрытиях, формирует геометрию и размещения для Unreal |
| Импорт зданий | Карта `/Game/ThirdPerson/Maps/Saint-Petersburg` | Создаёт библиотеку Static Mesh и группы HISM, сохраняет карту, проверяет размещения |
| Ландшафт и карта-подложка | Сейчас настроены под исходники Санкт-Петербурга | Восстанавливают доступные высоты из мешей подложки и привязывают TIFF по WLD |

**Общий анализ городов уже есть. Универсального импорта любого города в произвольный уровень пока нет.** Экспортёр, геопривязка и скрипты ландшафта содержат настройки Питера. Общий результат сравнения нескольких городов нельзя просто передать этому экспортёру как готовую карту: для другого города ещё нужны его регистрация участков, начало координат и целевой уровень.

Основная последовательность:

```text
ArtSource / выбранные папки
  → Run-CityAnalysis: подготовка каждой карты
  → Run-CrossMapComparison: отдельное общее сравнение
  → просмотр статистики и приблизительных замен
  → city-export: манифест зданий Санкт-Петербурга
  → Unreal: импорт мешей и HISM
  → подготовка/применение ландшафта
  → проверка сохранённой карты и материалов
```

Промежуточный экспорт — JSON-манифест с геометрией и матрицами. Создание `.fbx` для каждого дома не требуется: Unreal-драйвер передаёт данные нативным C++ инструментам проекта.

## 2. Что перенести

```text
CatchMeIfYouCan/
├── CatchMeIfYouCan.uproject
├── Config/
├── Content/
├── Source/
├── Binaries/Win64/                 # готовый модуль редактора
└── ImportWorld/
    ├── PIPELINE_RU.md
    ├── ArtSource/                  # исходники всех городов
    ├── Tools/                      # исходники инструментов и лаунчеры
    ├── Results/                    # прогоны, экспорты, ландшафт, логи
    └── Build/Rust/release/*.exe     # готовые Rust-программы
```

- Для нового анализа достаточно `ImportWorld` с `ArtSource`, `Tools`, папкой `Results` и готовыми EXE либо установленной средой сборки Rust.
- Для использования старых результатов перенеси соответствующие каталоги `Results` целиком, включая `cache`, `config.json`, контрольные точки и JSONL. Для переноса путей нужны также `Results/Relocation`.
- Для импорта в Unreal нужен сам проект: `.uproject`, `Config`, `Content`, `Source` и совместимый готовый модуль из `Binaries/Win64`.
- `Build/Rust/debug` и кеши Cargo переносить не обязательно. При работе с готовыми программами достаточно EXE из `release`.
- `Results/ProjectChecks` — архив проверок сборки проекта. Для анализа и импорта он не нужен. Внутри есть старые junction-ссылки `Content`; при копировании не разворачивай их в дополнительные копии игрового контента.

**Одного клона Git недостаточно:** `ImportWorld/ArtSource`, `ImportWorld/Results` и `ImportWorld/Build` находятся в `.gitignore`. Их нужно передать отдельно. Убедись также, что в передаваемой копии действительно находятся актуальные инструменты после переноса в `ImportWorld`.

При копировании исходников желательно сохранять даты изменения файлов. Анализатор использует путь, размер и `mtime` для проверки кеша. Исходники занимали примерно 14,3 ГиБ на момент переноса; дополнительно требуется место под результаты, резервные копии и сборку.

## 3. Что установить

### Только анализ готовыми EXE

Windows x64. Blender, отдельный Python, Unreal и Visual Studio для выполнения Rust-анализатора не требуются. Если Windows сообщает об отсутствующем `VCRUNTIME`/`MSVCP`, установи x64 runtime Microsoft Visual C++; это не среда разработки.

Если компьютер без среды разработки, запускай EXE из уже открытого PowerShell, как показано ниже. Лаунчер анализа `.ps1` может вызвать Cargo, если считает сборку устаревшей; лаунчер `Run-CityDeploy.ps1` вызывает сборку экспортёра и драйвера при каждом запуске.

### Сборка инструментов из исходников

Нужны Rust/Cargo и C++ Build Tools с Windows SDK для MSVC-цели. Проверенная здесь среда: `rustc 1.100.1`, `x86_64-pc-windows-msvc`. Зависимости зафиксированы в `Tools/BuildingDedupRust/Cargo.lock`; используй `--locked`.

```powershell
rustc --version
cargo --version
$env:CARGO_TARGET_DIR = Join-Path (Get-Location) 'ImportWorld/Build/Rust'
cargo build --release --locked --manifest-path ./ImportWorld/Tools/BuildingDedupRust/Cargo.toml --bins
if ($LASTEXITCODE -ne 0) { throw 'Сборка инструментов не завершилась' }
```

Первая сборка на компьютере может потребовать интернет для получения зависимостей. Готовые EXE этого не требуют.

### Unreal

Для готового модуля этой копии проверена **Unreal Engine 5.8.4**, Win64. В receipt указан BuildId `55116800`. Одна надпись «5.8» сама по себе не гарантирует совместимость DLL.

Сохрани вместе три файла:

```text
Binaries/Win64/UnrealEditor-CatchMeIfYouCan.dll
Binaries/Win64/UnrealEditor.modules
Binaries/Win64/CatchMeIfYouCanEditor.target
```

Совместимый готовый модуль позволяет открыть проект без локальной сборки C++. Если редактор сообщает о несовместимом модуле, нужна соответствующая сборка движка или пересборка модуля на компьютере со средой C++. Rust-сборка не пересобирает модуль Unreal.

Unreal-драйверы используют `PythonScriptPlugin`, `EditorScriptingUtilities` и `ProceduralMeshComponent`. Примеры запуска ниже явно включают их. Модуль `unreal` доступен внутри редактора; установка обычного Python не заменяет его.

### Повторная генерация ландшафта и старые Python-проверки

Для `prepare_terrain.py` и старых инструментов `BoxScanner` нужен отдельный Python с NumPy и Pillow. Здесь проверены Python 3.14, NumPy 2.4.3 и Pillow 12.1.1.

```powershell
py -3.14 -m venv ./ImportWorld/Build/Python
& ./ImportWorld/Build/Python/Scripts/python.exe -m pip install numpy==2.4.3 Pillow==12.1.1
```

Рабочий анализ городов выполняется на Rust. Старые Python-анализаторы оставлены для совместимости и проверок, их не нужно запускать вместе с новым анализом.

## 4. Задать пути на новом компьютере

Открой PowerShell в корне скопированного проекта и выполни:

```powershell
$ProjectPath = (Get-Location).Path
$WorldPath = Join-Path $ProjectPath 'ImportWorld'
$BinPath = Join-Path $WorldPath 'Build/Rust/release'
$ProjectFile = Join-Path $ProjectPath 'CatchMeIfYouCan.uproject'
$EditorExe = 'C:\Program Files\Epic Games\UE_5.8\Engine\Binaries\Win64\UnrealEditor.exe'
$EditorCmd = Join-Path (Split-Path $EditorExe -Parent) 'UnrealEditor-Cmd.exe'

Test-Path $ProjectFile
Test-Path (Join-Path $WorldPath 'ArtSource')
Test-Path (Join-Path $BinPath 'city-analyze.exe')
```

Для анализа путь к редактору не нужен. Для импорта подставь реальное расположение своего Unreal. Прямой EXE принимает `--editor`; в `Run-CityDeploy.ps1` путь задан переменной `$engineDir`.

EXE определяют `ImportWorld` по своему расположению и структуре папок. Поэтому оставляй их в `ImportWorld/Build/Rust/release`, а `Tools/BuildingDedupRust/Cargo.toml`, `ArtSource` и `Results` — внутри того же `ImportWorld`.

## 5. Если перенесены старые результаты и изменился путь проекта

В отчётах есть абсолютные пути. Простого перемещения EXE недостаточно, чтобы все старые отчёты ссылались на новый диск.

Если абсолютный путь сохранился, этот раздел обычно можно пропустить. Если путь изменился:

1. Сохрани резервную копию переносимых результатов.
2. Открой `Results/Relocation/paths.json`. Сохрани историю старых правил, добавь правила **из фактического предыдущего пути в новый**.
3. Запусти просмотр изменений, затем применение.

Пример добавления правил; `$PreviousProjectPath` замени на путь компьютера-источника:

```powershell
$PreviousProjectPath = 'D:\Files\Dev\CatchMeIfYouCan'
$RulesPath = Join-Path $WorldPath 'Results/Relocation/paths.json'
New-Item -ItemType Directory -Path (Split-Path $RulesPath -Parent) -Force | Out-Null
$Rules = @()
if (Test-Path $RulesPath) {
    $Rules = @(Get-Content -LiteralPath $RulesPath -Raw -Encoding utf8 | ConvertFrom-Json)
}
if ($PreviousProjectPath -ne $ProjectPath) {
    $Rules += [pscustomobject]@{
        Old = Join-Path $PreviousProjectPath 'ImportWorld'
        New = $WorldPath
    }
    $Rules += [pscustomobject]@{ Old = $PreviousProjectPath; New = $ProjectPath }
}
$RulesJson = $Rules | ConvertTo-Json -Depth 5
[IO.File]::WriteAllText($RulesPath, $RulesJson, [Text.UTF8Encoding]::new($false))

& "$BinPath/world-relocate.exe"
```

JSON правил сохраняется в UTF-8 без BOM: это важно и для Windows PowerShell 5.1. После проверки списка:

```powershell
& "$BinPath/world-relocate.exe" --apply
if ($LASTEXITCODE -ne 0) { throw 'Перенос ссылок не завершился' }
& "$BinPath/world-relocate.exe"
```

При повторном просмотре ожидается `PLAN: 0 ...`. Мигратор обновляет ссылки в JSON/JSONL, связанные хеши конфигураций и хеши отчётов в заголовках бинарного кеша. Геометрические числа не пересериализуются. Резервные данные находятся в `Results/Relocation/Originals`, `CacheHeaders`, `hashes.json`. Исторические логи не переписываются; ссылки-junction не обходятся. Сохранённая SQLite-конфигурация старого Python-инструмента переводится через эти правила при чтении.

**Продолжение нового анализатора после смены пути не гарантируется.** Его идентификатор включает абсолютные пути, состав файлов, размеры, даты и версию алгоритма. Мигратор не переименовывает каталоги `maps/<город>/<идентификатор>` и не пересчитывает подписи `prepared.json`. При изменившемся пути анализатор может начать новый каталог подготовки. Старые результаты сохраняются и могут использоваться по явным путям, например при экспорте.

Для наиболее предсказуемого продолжения долгого запуска на другом ПК нужны тот же абсолютный путь, те же исходники с сохранёнными датами, та же версия инструментов и параметры.

## 6. Выбрать папки и посмотреть план

Файл выбора: `Tools/CityAnalysis.folders.txt`. Впиши пути относительно `ArtSource`, по одному на строку:

```text
Moscow
Kazan
Nizhniy Novgorod
```

Пустые строки и строки с `#` игнорируются. Вложенные папки допустимы. Кавычки вокруг пути допустимы, запятые между строками не нужны. Обрабатываются выбранные папки рекурсивно. Повторяющиеся и вложенные в уже выбранную папки не удваивают файлы. Пустой список не запускает обработку.

План через лаунчер:

```powershell
& ./ImportWorld/Tools/Run-CityAnalysis.ps1 -PlanOnly -NoPause
```

Без Cargo, напрямую готовым EXE:

```powershell
& "$BinPath/city-analyze.exe" --folder-list "$WorldPath/Tools/CityAnalysis.folders.txt" --plan
```

Проверь `source_folders`, `cities`, `fbx_total`, `operation` и `run_directory`. Без выбранных папок план только перечислит доступные каталоги. План не читает геометрию и не запускает анализ; PowerShell-лаунчер при необходимости может выполнить сборку программ.

Альтернативный выбор через PowerShell: `-Folders @('Moscow','Kazan')`; через EXE: `--folder Moscow --folder Kazan`. `-FolderList`/`--folder-list` задаёт другой файл списка. `-All`/`--all` — только явный выбор всего дерева; не совмещай его со списком.

## 7. Этап A: подготовка выбранных карт

Двойной щелчок по `Tools/Run-CityAnalysis.cmd` использует общий файл списка. Или из PowerShell:

```powershell
& ./ImportWorld/Tools/Run-CityAnalysis.ps1 -Hours 12 -Workers 4
```

Без среды сборки:

```powershell
& "$BinPath/city-analyze.exe" --folder-list "$WorldPath/Tools/CityAnalysis.folders.txt" --seconds 43200 --workers 4 --samples 64
```

Запускай прямой EXE в уже открытом терминале, чтобы после завершения остался виден результат. CMD/PS1-лаунчеры сами ждут Enter после завершения или ошибки. `-NoPause` отключает это ожидание для автоматизации.

Этап читает бинарные FBX. Из `.blend` автоматически FBX не создаёт. `.blend` без соответствующего FBX и пропущенные ссылки отражаются в диагностике. TIFF/WLD не считаются зданиями.

Для каждой карты сохраняются:

```text
Results/CityAnalysis/maps/<город>/<идентификатор>/
    measurements/summary.json
    measurements/*.json
    measurements/measurements.csv
    measurements/quadrilaterals.csv
    optimization/cache/*.bin
    optimization/exact_groups.jsonl
    optimization/primitive_instances.jsonl
    optimization/primitive_placements.jsonl
    optimization/primitive_library.json
    optimization/unresolved.json
    optimization/summary.json
    prepared.json
```

Коробки измеряются без отсечения по одному допуску: в отчёте остаётся величина отклонения. При распознавании замен используются ограничение 3 м и дополнительные проверки формы; для примитивов также действует предел нормализованной ошибки 5%. Г/П-образные призматические здания могут представляться несколькими экземплярами общего куба с сохранением выемок и дворов. Это уменьшает библиотеку мешей, но может увеличить число инстансов.

Точные повторы нормализованной геометрии находятся внутри каталога каждой карты. Финальное сравнение похожих форм между всеми выбранными картами на этом этапе не запускается: итоговый `matching_started` равен `false`.

Ожидаемый итог: `prepared`, либо `prepared_with_source_errors`. `-MeasurementsOnly` выполняет только измерения; после него для общего сравнения всё равно нужна обычная подготовка.

## 8. Этап B: отдельное общее сравнение

Используй тот же список папок и тот же `Samples`, с которыми они были подготовлены:

```powershell
& ./ImportWorld/Tools/Run-CrossMapComparison.ps1 -PlanOnly -NoPause
& ./ImportWorld/Tools/Run-CrossMapComparison.ps1 -Hours 12 -Workers 4 -Neighbors 20 -Samples 64
```

Без Cargo:

```powershell
& "$BinPath/city-analyze.exe" --folder-list "$WorldPath/Tools/CityAnalysis.folders.txt" --cross-map --seconds 43200 --workers 4 --neighbors 20 --samples 64
```

Этот запуск требует готовую подготовку всех выбранных карт. Если её нет, он сообщает, что нужно подготовить, и не запускает подготовку автоматически. Геометрия берётся из кешей; исходные FBX повторно не разбираются, но их наличие и метаданные проверяются.

Каталог результата: `Results/CityAnalysis/cross_map_<идентификатор>/`. Внутри `optimization` находятся общий точный каталог, список кандидатов, результаты сравнений и предложения группировки.

Габариты не используются для отбора кандидатов. Формы нормализуются с положительным масштабированием по осям; признаки включают форму проекции, периметр, площадь, отверстия, компоненты, распределение углов и мягкие признаки количества вершин/граней. Используются два индекса, один из которых игнорирует количество вершин/граней.

Сравнение ограничено выбранными соседями, поэтому оно может пропустить совпадения. Увеличение `Neighbors` увеличивает работу. Приблизительные группы — предложения для просмотра, не доказательство полной идентичности. Сценарии: 0,5%, 1%, 2%, 3%, 5% нормализованной ошибки с физическим пределом 3 м. Группа требует совпадения каждого участника с представителем, без цепочек сходства. Выбранный план для экспортёра — `proposal_placements_2pct.jsonl`.

Ожидаемый итог внешнего запуска: `complete` или `complete_with_source_errors`. В `optimization/summary.json` полный завершённый поиск обозначается `complete_bounded_candidate_search`.

## 9. Прогресс, остановка и продолжение

Общее окно показывает этап, текущие карту/файл, количество обработанных FBX, объектов, ошибок, проверенных и оставшихся пар, время и доступную оценку оставшегося сравнения.

```text
Results/CityAnalysis/latest-run.json    # указатель на последний запуск
<каталог запуска>/progress.json        # текущие счётчики
<каталог запуска>/console.log          # общий текстовый журнал
<каталог запуска>/summary.json         # итог/частичный итог
<каталог запуска>/failure.json         # ошибка внешнего запуска, если возникла
```

12 часов — общий бюджет одного запуска по всем выбранным папкам, а не по 12 часов каждой карте. У подготовки и отдельно запущенного сравнения свои бюджеты. Это предел работы с кооперативной остановкой: завершение текущей операции и сохранение отчётов могут занять дополнительное время. Фиксированное время завершения полного города не обещается.

Для остановки нажми Ctrl+C и дождись сохранения. Продолжение — та же команда с теми же исходниками и настройками. Не удаляй кеши и контрольные точки. По умолчанию программа препятствует автоматическому сну Windows во время анализа; ручной сон, выключение и закрытие крышки с соответствующей политикой питания не отменяются. `-AllowSleep` разрешает обычный автоматический сон.

Основные параметры:

| PowerShell / EXE | Назначение |
| --- | --- |
| `-Hours` / `--seconds` | Общий бюджет текущего запуска; по умолчанию 12 ч / 43 200 с |
| `-Workers` / `--workers` | Число рабочих потоков, по умолчанию 4; при нехватке памяти уменьшить |
| `-Samples` / `--samples` | Число точек выборки для сравнения поверхности, по умолчанию 64; изменение требует соответствующей подготовки |
| `-Neighbors` / `--neighbors` | Ограничение соседей в поиске кандидатов, по умолчанию 20; не меняет геометрический допуск |
| `-Root` / `--root` | Корень исходников, по умолчанию `ImportWorld/ArtSource`; выбранные папки должны лежать внутри него |
| `-OutputRoot` / `--output` | Корень результатов, по умолчанию `ImportWorld/Results/CityAnalysis`; должен быть отдельно от дерева исходников |

Пределы 3 м и сценарии относительной ошибки заданы алгоритмом; параметра `-Tolerance` у этих лаунчеров нет.

| Код выхода анализатора | Значение |
| --- | --- |
| 0 | Этап завершён |
| 2 | Частичный результат: бюджет/остановка; можно продолжить |
| 3 | Этап завершён с ошибками или непокрытыми исходниками; изучить отчёты |
| 1 | Критическая ошибка; изучить консоль и `failure.json` |

## 10. Экспорт Санкт-Петербурга без запуска Unreal

### Использовать уже сохранённый полный анализ

Текущие настройки по умолчанию читают:

```text
Results/BuildingDedupRust/saint_petersburg_3m_v2/
Results/BoxScanner/20261203_200347_688090/
```

Проверочный экспорт участка 1 × 1 км в отдельный каталог:

```powershell
$ExportPath = Join-Path $WorldPath 'Results/Validation/MyExport1km'
& "$BinPath/city-export.exe" --area-m 1000 --center-m 1500,500 --cell-m 256 --out "$ExportPath"
if ($LASTEXITCODE -ne 0) { throw 'Экспорт не завершился' }
Get-Content (Join-Path $ExportPath 'summary.json') -Raw | ConvertFrom-Json
```

На перенесённых текущих данных этот участок дал 55 зданий, 9 мешей, 82 инстанса и 23 группы. Это проверочный пример, не ожидаемые числа для произвольного нового анализа.

Полный экспорт без импорта:

```powershell
$ExportPath = Join-Path $WorldPath 'Results/CityImport/MySPBFull'
& "$BinPath/city-export.exe" --full --out "$ExportPath"
```

Результаты: `manifest.json` с геометрией и матрицами, `instance_sources.jsonl` со связью размещений с исходными объектами, `summary.json` со статистикой. Экспортёр регистрирует участки Питера и удаляет физические дубли на их перекрытиях отдельно от повторного использования формы.

### Использовать новый анализ Питера

Подготовь и сравни **только** `Saint-Petersburg` отдельным запуском, затем возьми его фактический каталог `cross_map_...` из `latest-run.json`. Завершённый результат совместимого формата передаётся явно:

```powershell
$LastRun = Get-Content "$WorldPath/Results/CityAnalysis/latest-run.json" -Raw | ConvertFrom-Json
$ComparisonPath = $LastRun.run_directory
$ExportPath = Join-Path $WorldPath 'Results/CityImport/MySPBAnalysisExport'
& "$BinPath/city-export.exe" --run "$ComparisonPath/optimization" --scan "$ComparisonPath/measurements" --area-m 1000 --center-m 1500,500 --out "$ExportPath"
```

До запуска проверь, что `latest-run.json` указывает именно на завершённое сравнение одного Питера, а не на подготовку или смешанный набор городов. Экспортёр требует завершённый `optimization/summary.json`, библиотеку и размещения, кеши и отчёты измерений. Текущая геопривязка ожидает исходную структуру участков Питера, включая опорный участок `10`.

## 11. Импорт в Unreal

Перед импортом закрой редактор этого проекта. Целевая карта должна существовать в `Content/ThirdPerson/Maps/Saint-Petersburg.umap`; при переносе готового проекта она входит в `Content`.

**Импорт сохраняет изменения этой карты.** Сгенерированные группы заменяются выбранным набором зданий, поэтому импорт маленького участка не является отдельной пробной картой. Для эксперимента используй копию проекта либо заранее подготовленную резервную копию. Драйвер также сохраняет собственную резервную копию уровня.

### Готовый путь по сохранённому анализу Питера

Проверка расположения программ и проекта:

```powershell
& "$BinPath/city-deploy.exe" --plan --editor "$EditorExe"
```

План не запускает экспорт или редактор и не проверяет всю совместимость движка/полноту исходных данных.

Полный запуск:

```powershell
& "$BinPath/city-deploy.exe" --full --editor "$EditorExe"
```

Этот драйвер сначала выполняет экспорт из **сохранённых путей по умолчанию**, затем запускает Unreal без рендера, импортирует и проверяет сохранённую карту. Он не подхватывает автоматически последний `cross_map` и не принимает `--run`/`--scan`.

Вариант с лаунчером и ожиданием Enter:

```powershell
& ./ImportWorld/Tools/BuildingDedupRust/Run-CityDeploy.ps1 -Full
```

В нём предварительно проверь `$engineDir`; он вызывает Cargo. `-ExportOnly` завершает работу после экспорта, `-BuildEditor` явно включает сборку C++ модуля, `-PlanOnly` показывает план. Бюджет анализа 12 часов на `city-deploy` не распространяется.

По умолчанию полный запуск пишет `Results/CityImport/SPB_Full_import/`: `deployment.json`, `import_report.json`, `verification.json`, `unreal.log`, `unreal_stdout.log`, резервные копии. Успех — `success: true` в отчётах и согласованные счётчики, а не только завершение процесса.

### Импорт собственного уже подготовленного манифеста

Если экспорт сделан с явными `--run`/`--scan` или в отдельный каталог, импортируй именно его. `$ExportPath` должен указывать на нужный экспорт:

```powershell
$env:CITY_IMPORT_OUTPUT = $ExportPath
$env:CITY_IMPORT_MANIFEST = Join-Path $ExportPath 'manifest.json'
$env:CITY_IMPORT_NO_RENDER = '1'
Remove-Item Env:CITY_PRESERVE_SNAPSHOT -ErrorAction SilentlyContinue
$ImportScript = Join-Path $WorldPath 'Tools/CityImport/import_and_preview.py'
$ImportLog = Join-Path $ExportPath 'unreal.log'

& $EditorCmd $ProjectFile '/Game/ThirdPerson/Maps/Saint-Petersburg' '-EnablePlugins=PythonScriptPlugin,EditorScriptingUtilities,ProceduralMeshComponent' '-run=pythonscript' "-script=$ImportScript" '-NullRHI' '-Unattended' '-NoSplash' '-NoSound' "-abslog=$ImportLog"
```

Этот путь выполняет импорт и проверку без скриншотов. Проверь `import_report.json` и `verification.json` в `$ExportPath`.

Для проверки с изображением используй обычный `UnrealEditor.exe`, `-RenderOffscreen` и `-ExecutePythonScript=<полный путь к import_and_preview.py>` вместо `-run=pythonscript`, `-script` и `-NullRHI`; переменную `CITY_IMPORT_NO_RENDER` убери. Рендерящая проверка завершает редактор после сохранения изображений.

## 12. Ландшафт и картографическая подложка Питера

Этот набор использует сохранённый скан `Results/BoxScanner/20261203_200347_688090`, полный экспорт/импорт `Results/CityImport/SPB_Full_import` и исходные TIFF/WLD. Скрипты не ищут автоматически последний произвольный экспорт. При переходе на другой набор источников эти ссылки и геопривязку нужно согласованно перенастроить.

Если `Results/CityTerrain` уже содержит готовые PNG, R16 и `terrain.json`, их можно перенести и применить без повторного ресэмплинга. Для повторной подготовки:

```powershell
& "$BinPath/city-ground.exe"
& ./ImportWorld/Build/Python/Scripts/python.exe ./ImportWorld/Tools/CityImport/prepare_terrain.py
```

`city-ground` извлекает меши подложки в `ground_surfaces.json`. Python-этап привязывает изображения через WLD, строит четыре PNG-атласа и четыре 16-битные little-endian heightmap `.r16`, пишет `terrain.json`.

Это высоты, доступные в исходных мешах, а не отдельная автоматически загруженная DEM. В текущих данных рельефные участки ограничены; остальные плоские, а пробелы между изображениями заполнены нейтральным цветом. Покрытие Landscape не означает наличие подробного исходного рельефа в каждой точке.

Применение в Unreal:

```powershell
$TerrainScript = Join-Path $WorldPath 'Tools/CityImport/apply_terrain.py'
& $EditorCmd $ProjectFile '/Game/ThirdPerson/Maps/Saint-Petersburg' '-EnablePlugins=PythonScriptPlugin,EditorScriptingUtilities,ProceduralMeshComponent' '-run=pythonscript' "-script=$TerrainScript" '-NullRHI' '-Unattended' '-NoSplash' '-NoSound'
```

Этап импортирует текстуры, создаёт/обновляет Landscape, сохраняет уровень и проверяет здания. Результаты — `Results/CityTerrain/terrain_import_report.json`, `verification.json`, `completed.json`. Скрипт `terrain_preview.py` предназначен для отдельной рендерящей проверки.

Анализ хранит исходные FBX world coordinates в сантиметрах. Экспортёр сводит участки отдельно. Итоговая география в Unreal: `+X` восток, `+Y` юг, `+Z` вверх; исходный экспортный манифест имеет явное преобразование север/юг при импорте. Не добавляй ручное повторное отражение координат поверх импортёра.

## 13. Материалы, пивоты и производительность

В библиотеке переиспользуются общие меши, на карте стоят их экземпляры в HISM-группах по пространственным ячейкам. Пивот группы находится в центре её геометрических границ; мировые положения зданий компенсируются локальными матрицами экземпляров.

`M_CityWorldGrid` использует мировые координаты; размер клетки по умолчанию 100 см и не зависит от масштаба экземпляра. Для собственных равномерных материалов также нужен подходящий world-aligned/triplanar mapping либо корректная развёртка. Назначение материала само по себе не восстанавливает исходные UV.

Чтобы назначить материал отдельному дому, перетащи Material/Material Instance из Content Browser на геометрию дома в viewport, вне Play/Simulate. Стабильный ID связывает все его части. Назначение через `Materials` в Details относится к выбранной группе. Разные материалы могут увеличивать число HISM-групп и отрисовок.

Текущая схема HISM не является автоматическим стримингом: World Partition/HLOD не настроены этим пайплайном. Полноценные коллизии для всех сложных зданий также не готовы; базовая коллизия есть у коробок. Число уникальных мешей, число инстансов, число групп и FPS — разные показатели. Производительность полной карты нужно измерять в целевом игровом режиме.

## 14. Форматы и что сохранять

| Формат/файл | Назначение |
| --- | --- |
| `measurements/*.json` | Исходный FBX, IDs геометрии/модели, матрица, размеры, отклонения, диагностика |
| `measurements.csv`, `quadrilaterals.csv` | Просмотр измерений таблицей |
| `exact_groups.jsonl` | Представитель точной нормализованной формы и её размещения |
| `primitive_instances.jsonl` | Шаблон примитива и матрица каждого компонента |
| `near_pairs.jsonl` | Сравнённые похожие формы и ошибки |
| `proposal_groups.csv` | Группировки по сценариям допуска |
| `proposal_placements_2pct.jsonl` | Предлагаемые размещения представителей при 2% |
| `cache/*.bin` | Bincode-кеш геометрии и признаков; читается нашими Rust-программами |
| `candidate_pairs.bin`, `checkpoint.json` | Кандидаты и продолжение сравнений |
| `manifest.json`, `instance_sources.jsonl` | Вход для Unreal и связь каждого экземпляра с исходным строением |
| PNG, R16, `terrain.json` | Изображения, высоты и размещение Landscape |
| `catalog.sqlite3` и его WAL/SHM | Старый Python-каталог; переносить комплектом при остановленном процессе |
| `progress.json`, `summary.json`, `*.log` | Прогресс, итоги, ошибки |

JSONL — одна JSON-запись на строку. В `near_pairs.jsonl` поля внутри `normalized_unit_space_metrics` измерены в нормализованных координатах, даже если историческое имя поля заканчивается на `_m`. Физическая оценка отдельно записана в `worst_case_error_bound_m`.

Кеши, конфигурации, измерения и контрольные точки одного прогона образуют комплект. Не смешивай файлы разных каталогов и не редактируй JSON вручную для обхода проверки хешей. `unresolved.json` и ошибки исходников нужно разобрать отдельно; успешное завершение части работы не делает эти объекты автоматически импортированными.

## 15. Проверка установки и типичные проблемы

При наличии среды сборки:

```powershell
$env:CARGO_TARGET_DIR = Join-Path $WorldPath 'Build/Rust'
cargo test --locked --manifest-path ./ImportWorld/Tools/BuildingDedupRust/Cargo.toml
& ./ImportWorld/Build/Python/Scripts/python.exe -m unittest discover -s ./ImportWorld/Tools/BoxScanner -p 'test_*.py'
```

Тесты используют искусственные FBX и временные каталоги. Они не запускают полный анализ реальных городов и не импортируют карту в Unreal. При переносе проверены 45 Rust-тестов и 28 Python-тестов, планы всех семи PS1-лаунчеров, CMD-вход и реальный экспорт участка Питера. Это не заменяет проверку импорта в установленной на другом ПК сборке Unreal.

| Сообщение/ситуация | Что проверить |
| --- | --- |
| `No folders selected` | Активные строки файла списка; примеры с `#` не выбирают города |
| `need preparation first` | Завершён этап A; те же папки, пути, Samples, исходники и версия кода |
| `Source FBX changed`, `FBX inventory changed` | Размеры/даты и состав файлов; после реального изменения нужна новая подготовка |
| `Stale geometry cache`, `Analysis settings changed` | Согласованность отчётов/кеша/конфигурации; после переноса — миграция путей; для других настроек — новый каталог |
| `Another analysis...` | Нет ли живого запуска с тем же OutputRoot; существование файла lock само по себе не означает живой процесс |
| `Anchor tile 10 missing`, ошибка регистрации | В экспортёр попал неподходящий или неполный набор Питера либо смешанные города |
| `Selected area exceeds existing landscape` | Тестовый импорт вне покрытия текущего Landscape; подготовить нужную землю |
| Unreal просит пересобрать модуль | Совместимость движка, DLL, `.modules` и receipt; наличие нативных классов проекта |
| Нет модуля `unreal` в обычном Python | Editor-драйвер запускается через Unreal, а не через `py` |
| Скрипт PS1 заблокирован политикой | Запускать CMD-лаунчер либо `powershell.exe -NoProfile -ExecutionPolicy Bypass -File <скрипт> ...` для конкретного запуска |

Минимальная проверка без сборки: показать план выбранных папок готовым EXE, проверить перенос старых ссылок при необходимости, выполнить отдельный экспорт участка. Только после этого запускать нужный полный этап.
