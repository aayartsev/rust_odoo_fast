# rust_odoo_fast

Репозиторий модуля ускорения сборки статических ресурсов Odoo.

Модуль [`rust_odoo_fast_assets`](rust_odoo_fast_assets/README.MD) перехватывает сборку файлов модулей для браузера ([бандл](docs/glossary.md#bandl)) и отдаёт вычислительную часть программе на Rust. Список файлов, чтение и сохранение вложений остаются у ORM Odoo.

## Как собрать программу

На машине с Rust, из каталога репозитория:

```bash
./rust_odoo_fast_assets/scripts/build.sh
```

Скрипт кладёт исполняемый файл в `rust_odoo_fast_assets/bin/<архитектура>/rust_odoo_fast_assets`. Первая версия рассчитана на Linux x86_64. Программа должна запускаться там, где работает Odoo. Если стенд в контейнере, одного успешного запуска на хосте мало.

## Как включить на стенде odpm

Рабочий каталог стенда: `/home/yartsev/projects/speed_odoo_with_rust-20`.

```bash
odpm -d rust_odoo_fast_assets -i web,rust_odoo_fast_assets
```

Затем откройте `http://localhost:8069/web`. Для режима отладки ассетов откройте тот же адрес с `debug=assets`.

Если odpm сообщает о расхождении базы, на этом стенде его принимают флагом `--accept-database-drift=data_dir_empty_changed`.

Если бинарника нет, Odoo собирает бандл исходным Python и пишет предупреждение в журнал. Запасной путь при падении программы задаётся системным параметром `rust_odoo_fast_assets.fallback_on_crash`.

Подробности устройства — в [`docs/`](docs/).
