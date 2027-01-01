# Сборка Luce Core и Luce Explorer

[Вернуться к описанию проекта](../README.md)

## Требования

Для общей сборки под Windows x64 нужны Rust 1.100 или новее с целевой платформой MSVC, Visual Studio Build Tools с инструментами C++, Windows SDK и PowerShell. Выполняйте команды из корня репозитория.

## Портативный пакет

Исходники Core находятся в `apps/luce-core`. Команды Cargo для Core выполняются из корня репозитория. У Explorer отдельный проект Cargo в `apps/luce-explorer` со своим `Cargo.lock` и настройками MSVC. Для самостоятельной сборки Explorer нужен Rust 1.100 или новее.

Запустите из корня репозитория в PowerShell одну из команд.

```powershell
# Оба приложения из исходников → target\portable\Luce Core.exe
.\Build-Portable.ps1

# Только проводник и лицензии → target\explorer\
.\Build-Portable.ps1 -ExplorerOnly

# Оба приложения в отдельной папке для проверки
.\Build-Portable.ps1 -OutputDir '.\target\portable-test'

# Повторно использовать готовый Explorer из указанной папки
.\Build-Portable.ps1 -ExplorerDir 'C:\Builds\Luce Explorer' -OutputDir '.\target\portable-test'
```

По умолчанию скрипт запускает `apps/luce-explorer/Build-Compact.ps1`, проверяет имя продукта, подготавливает `Luce Explorer.exe`, `LICENSE` и `THIRD-PARTY-NOTICES.md` в `target/portable-input`, затем запускает тесты Core и собирает портативный EXE. Для повторного использования кэша сборки Explorer можно задать абсолютный путь в `LUCE_EXPLORER_TARGET_DIR`.

Используйте отдельный `-OutputDir` для тестов, чтобы сохранить прежние файлы. Встроенный Explorer распаковывается в `Modules\Luce Explorer` рядом с Core при первом открытии или подтверждённом включении замены Проводника.

## Общая версия и обновления

Номер версии задаётся в `[workspace.package]` корневого `Cargo.toml`. После изменения запустите `.\scripts\Sync-Version.ps1`. Скрипт копирует номер в проект Explorer и обновляет оба файла `Cargo.lock` с помощью локального кэша Cargo. Сборка проверяет совпадение версий в проектах и готовых EXE.

Для стабильного релиза прикрепите один общий EXE с номером версии. Например, для тега `v1.4.1` подойдёт `Luce-Core-1.4.1-windows-x64.exe`. Для следующих релизов меняйте номер и в теге, и в имени файла. Также поддерживаются имена `luce-core.exe` и `Luce.Core.exe`. Core проверяет размер, SHA-256 из GitHub Releases, номер версии и метку общей сборки.

После установки выйдите через трей из Explorer и Core, затем снова запустите Core. Если Explorer занят, обновление модуля откладывается. Профиль Explorer сохраняется. Прежний EXE Core остаётся рядом с новым под именем вида `Luce Core.exe.v1.4.0.bak`. Для возврата закройте оба приложения, переместите новый EXE в другую папку и верните резервной копии исходное имя. Существующую резервную копию установщик не перезаписывает.
