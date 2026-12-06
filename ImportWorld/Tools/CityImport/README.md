# Petersburg test-area import

Общая инструкция переноса и запуска, актуальные ограничения экспортёра и команды для другого компьютера: [PIPELINE_RU.md](../../PIPELINE_RU.md). Ниже — подробности реализации и история этапов Питера.

## Геопривязанный Landscape

`city-ground` извлекает исходные сетки подложек FBX, сохраняя мировые координаты и высоты. `prepare_terrain.py` сверяет WLD с регистрацией зданий, создаёт четыре картографических PNG-атласа и четыре R16 heightmap. Исходные файлы не изменяются. `apply_terrain.py` в Unreal импортирует текстуры, создаёт четыре нативных Landscape по 64 компонента и повторно проверяет все размещения зданий. Отчёты и резервная копия находятся в `ImportWorld/Results/CityTerrain`.

Landscape покрывает примерно 101 × 65 км в координатах исходной сцены. Рельеф восстановлен из сеток подложек первых трёх FBX; остальные участки плоские. У карт есть только покрытие, присутствовавшее в 18 исходных TIFF: пробелы между выгрузками заполнены нейтральным цветом. Изображения привязаны через мировые XY, север находится у верхнего края каждого атласа. Картографический материал Unlit сохраняет читаемость исходных цветов.

Итоговая система Unreal: **+X восток, +Y юг, +Z вверх**. Старый манифест хранит +Y на север; импортёр отражает HISM-компонент целиком по Y и помечает Actor тегом `SPB_GEO_EAST_SOUTH_UP`. Это сохраняет общий инстансинг и устраняет зеркальность географии. Для Landscape развёрнуты строки heightmap и вертикальное отображение UV. Проверка размещений учитывает явный переход систем координат. Повторное применение правки не отражает здания второй раз.

Служебный Blender `Cube` из четвёртого FBX находился за тысячи километров от города. Его группа сохранена в `SPB_Quarantine`, скрыта и исключена из границ Landscape. Геометрия остальных зданий не перемещалась. Экспортёр также пропускает этот подтверждённый служебный объект в следующих прогонах. Проверка рендера — `terrain_preview.py`: общий вид и одинаковый крупный план со зданиями/без зданий.

`ground_contact_audit.json` проверяет приблизительную разницу между нижней гранью здания и высотой Landscape в центре его габаритов. У 74 987 из 76 229 зданий разница не превышает 3 м; 1 242 требуют отдельного разбора высот. В исходниках смешаны рельефные участки 1–3 и плоские участки, в том числе в перекрытиях. Это диагностическая проверка, а не точный тест контакта коллизий. Высоты зданий автоматически не менялись.

## Материал на отдельное строение

В редакторе перетащите один Material или Material Instance из Content Browser
на крышу или стену дома в окне уровня. Инструмент найдёт исходное строение и
назначит материал всем его частям, в том числе в соседних ячейках. Соседние
дома с тем же мешем сохранят свой материал. В уведомлении появится количество
переназначенных частей. Поддерживаются Ctrl+Z, Ctrl+Y и Save All.

Назначение через `Materials` в Details относится ко всей выбранной HISM-группе.
Для отдельного дома используйте именно перетаскивание на геометрию в viewport.
Нужна обычная работа редактора, вне Play/Simulate.

Экземпляры перегруппировываются по ячейке, мешу и материалу. Новые ассеты мешей
не создаются; инстансинг сохраняется, а разные материалы добавляют группы
отрисовки. Пивот затронутой группы пересчитывается без смещения зданий.
Строению соответствует стабильный ID исходного FBX/geometry/model, сохранённый
в карте. Импортёр восстанавливает индивидуальные материалы при повторном импорте
тех же зданий. Исходные индексы экземпляров после смены материала могут измениться;
проверка экспорта использует стабильные ID.

Текущая карта уже содержит ID; для старых карт предусмотрен
`CityBuildingMaterialLibrary.initialize_building_ids(<instance_sources.jsonl>)`.
Сохраните карту после инициализации. Удаление/добавление экземпляров вручную
в обход инструмента может рассинхронизировать эти ID; инструмент откажется
назначать материал группе с несовпадающим числом ID и экземпляров.

Равномерный физический масштаб текстур задаётся самим материалом, например через
world-aligned/triplanar mapping. Назначение материала само по себе UV не меняет.

Проверки: `test_building_materials.py` (отдельная копия карты, Undo/Redo,
сохранение/загрузка и ориентация экземпляров), `test_building_material_ui.py`
(настоящее перетаскивание), `verify_building_material_geometry.py` (сверка всей
тестовой карты с экспортом). Отчёты: `ImportWorld/Results/BuildingMaterials`.
Проверку Undo/Redo запускайте через обычный редактор с
`-ExecutePythonScript=.../run_building_material_tests_editor.py`, а не через
`-run=pythonscript`: нужен рабочий редакторский буфер транзакций.

## Один запуск на Rust

Полный импорт всех 18 кусков: `Run-CityDeploy.ps1 -Full`. Каталог отчётов: `ImportWorld/Results/CityImport/SPB_Full_import`. Режим работает без рендера, с проверкой после сохранения. Консоль показывает счётчики готовых/оставшихся мешей и групп, сохраняет `console.log` и ждёт Enter после завершения или ошибки. Резервная копия текущей карты создаётся до изменений. Используются текущие допуски 2% / максимум 3 м. Здания за границами существующего Landscape тоже импортируются; земля автоматически не расширяется, World Partition не создаётся.

Из корня проекта:

```powershell
& ./ImportWorld/Tools/BuildingDedupRust/Run-CityDeploy.ps1 -AreaMetres 4000 -CenterMetres '0,0'
```

Скрипт собирает `city-export` и `city-deploy`, экспортирует квадрат 4 × 4 км, запускает Unreal в фоне, сохраняет карту, повторно загружает её и проверяет каждую трансформацию, центры групп, материал и направление граней. Окно остаётся открытым до Enter. Перед запуском закройте открытый редактор этого проекта. Для первой сборки C++ модуля добавьте `-BuildEditor`; `-ExportOnly` подготовит файлы без запуска Unreal, `-NoPause` подходит для автоматического запуска.

Вся обработка геометрии и управление запуском написаны на Rust. Python используется только как тонкий драйвер Editor API; создание мешей выполняется нативным C++ модулем проекта.

Результаты по умолчанию: `ImportWorld/Results/CityImport/SPB_4km`. `deployment.json` содержит итог и проверку; `unreal.log` — лог Unreal; `instance_sources.jsonl` сопоставляет каждый экземпляр в группе с исходным FBX, geometry ID и model ID. Перед заменой своих групп импортёр сохраняет текущую карту в подпапке `Backups`. Другие Actors не заменяются. Выбранная область должна помещаться в существующий Landscape, иначе импорт останавливается до изменения зданий.

Параметры напрямую для готового EXE:

```powershell
& ./ImportWorld/Build/Rust/release/city-deploy.exe --area-m 4000 --center-m 0,0 --cell-m 256 --out ./ImportWorld/Results/CityImport/SPB_4km
```

Отдельный путь `--out` нужен для независимых отчётов разных прогонов. Целевая карта — существующая `/Game/ThirdPerson/Maps/Saint-Petersburg`; каждый полный импорт заменяет её предыдущие сгенерированные группы выбранной областью. Общая библиотека мешей сохраняется в `CityGenerated/SPB_Test` для совместимости с первым тестом. Лишние ранее созданные ассеты автоматически не удаляются.

The Rust exporter reads the completed `saint_petersburg_3m_v2` analysis. It registers the 18 source tiles using repeated OSM building IDs, checks registration loops and uses the raster world file for the one disconnected tile. It removes overlapping exports of the same numeric OSM building ID only when their registered positions and footprints agree.

The default manifest contains a 1 km square inside the existing Petersburg landscape. Primitive fits use the agreed 3 m limit. Other geometry uses the optimizer's 2% proposal placements with a 3 m physical error cap. These remain approximate substitutions, not exact duplicates.

## Generate and check

From `ImportWorld/Tools/BuildingDedupRust`, with Cargo available:

```powershell
$env:CARGO_TARGET_DIR='D:\Files\Dev\CatchMeIfYouCan\ImportWorld\Build\Rust'
cargo test --bin city-export
cargo build --release --bin city-export
& "$env:CARGO_TARGET_DIR/release/city-export.exe"
```

Outputs: `ImportWorld/Results/CityImport/SPB_Test/manifest.json` and `summary.json`.

## Import

Build `CatchMeIfYouCanEditor Win64 Development` first. Run UnrealEditor-Cmd with the project, `-EnablePlugins=PythonScriptPlugin,EditorScriptingUtilities -run=pythonscript -script=<absolute path to import_test_area.py> -NullRHI -Unattended -NoSplash -NoSound`.

The driver backs up the existing map once under `ImportWorld/Results/CityImport/Backups`, imports native static mesh assets into `/Game/ThirdPerson/CityGenerated/SPB_Test`, creates tagged native HISM batch actors in `/Game/ThirdPerson/Maps/Saint-Petersburg`, and saves the map. Reimport replaces only its own tagged actors. Landscape, sky and light actors are retained. Python is needed only for the editor driver; saved level actors are C++ classes.

For a rendered reimport and verification in one editor session, use `-ExecutePythonScript=<absolute path to import_and_preview.py> -RenderOffscreen` instead of the commandlet arguments, and include `ProceduralMeshComponent` in the command-line plugin list.

Each HISM actor covers one mesh in one 256 m cell. Its origin is the center of the aggregate geometry bounds in XYZ; local instance translations compensate for the move. Actor ticking, overlap generation, navigation contribution and dynamic shadows are disabled. Instance distance culling ends at 1.5 km. Cubes have simple box collision; other prototypes currently have no collision. Geometry has rebuilt flat normals and planar UVs.

`M_CityWorldGrid` is a shared procedural surface grid in world coordinates. `GridCellSizeCm` defaults to 100 cm per checker square, independently of instance scale, UVs and actor pivot. A surface tangent basis preserves square dimensions on rotated walls. Pixel-footprint integration filters the checker at distance.

To update material and pivots of existing generated groups without recreating actors or resetting placement, run `update_material_and_pivots.py` as the rendered editor entry point. It backs up the current map, records instance world transforms, applies the update and reloads/verifies the saved level. The same pivot/material behavior is used for future manifest imports.

`verify_and_preview.py`, run in a rendered Unreal Editor via `-ExecutePythonScript`, reloads the saved map, checks every serialized instance transform and captures an overview. Add `ProceduralMeshComponent` to the command-line `-EnablePlugins` list to also compare generated face winding against Unreal's stock cube. The driver keeps Python alive until the deferred render is saved. Read `ImportWorld/Results/CityImport/import_report.json` and `verification.json` for results.

## Current limits

This is a bounded import test, not a full-city streaming implementation or an FPS benchmark. The existing map has no World Partition. HISM cell grouping does not unload cells by itself. Full-city deployment still needs streaming/HLOD policy, complete collision, final materials and a measured rendering budget. `city-export --full` prepares a full manifest only; do not treat it as a completed full-city import.
