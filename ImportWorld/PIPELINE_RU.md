# ImportWorld — от FBX до карты Unreal

Команды для PowerShell из корня проекта. Нужны UE 5.8 с собранным модулем проекта, Rust/Cargo для сборки тулз и Python для ландшафта. Закрой редактор перед импортом. Для UE в другой папке укажи `-EngineDir`.

## 1. Подготовь исходники

В `ImportWorld/ArtSource/Miami/<участок>/` положи бинарный FBX 7.x с объектами и сеткой `EXPORT_OSM_MAPNIK*`. Рядом положи `OSM_MAPNIK_WM.tif` и `OSM_MAPNIK_WM.wld`. Сохрани исходные координаты участков.

## 2. Собери карту

```powershell
py -m pip install numpy Pillow   # один раз
& ./ImportWorld/Tools/CityImport/Run-CityImport.ps1 -City Miami -WithTerrain
```

Тулза находит примитивы и повторы в городе, затем сверяет формы с [общей библиотекой](AssetLibrary/city-meshes.bin.gz). Уже импортированные меши берутся по путям Unreal. Новые меши сохраняются в `Content/ThirdPerson/CityGenerated/Shared` и добавляются в библиотеку после проверки карты.

Команда сохраняет здания, четыре участка Landscape с высотами из FBX и текстурами карты. Результат открывай в `Content/ThirdPerson/Maps/Miami.umap`. Текстуры и материалы лежат в `Content/ThirdPerson/CityGenerated/Terrain/Miami`.

## Отдельные этапы

| Команда | Результат |
| --- | --- |
| `-City Miami -PlanOnly` | Выгрузка размещений, путей к мешам и новой геометрии в `manifest.json` рядом с отчётом импорта. |
| `-City Miami` | Импорт зданий и обновление библиотеки. |
| `-City Miami -TerrainOnly` | Ландшафт для уже импортированных зданий из этого прогона. |

Все параметры передаются `Run-CityImport.ps1`. `-MapName` меняет имя уровня.

Проверь `success: true` в `Results/CityImport/Incremental/Miami/import-report.json` и `Results/CityTerrain/Incremental/Miami/terrain-report.json` внутри `ImportWorld`.

На другом ПК после клонирования выполни `git lfs pull`, чтобы получить карты. Для импорта нового города добавь его исходники в `ArtSource`.
