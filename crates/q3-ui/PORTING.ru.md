[English](PORTING.md) · **Русский**

# Нативный UI baseq3

Список компоновщика retail `code/q3_ui/ui.q3asm` содержит 39 единиц трансляции UI. Счётчики используют определения функций Clang при определённом `Q3_VM` и неопределённом `MISSIONPACK`. Ассемблерный мост системных вызовов и общие игровые/математические объекты — это линкуемые зависимости. Базовый уровень — рабочее дерево на начало этого прохода, включая незавершённую работу над меню. Заглушки точек входа считаются отсутствующими. Каждая приведённая ниже ссылка указывает на реализацию. Тесты кадров и взаимодействия покрывают перечисленные здесь пути.

| Файл | Определений в retail | Реализаций до | Реализаций после |
|---|---:|---:|---:|
| ui_main.c | 3 | 3 | 3 |
| ui_gameinfo.c | 28 | 28 | 28 |
| ui_atoms.c | 40 | 38 | 40 |
| ui_cinematics.c | 6 | 6 | 6 |
| ui_connect.c | 5 | 5 | 5 |
| ui_controls2.c | 22 | 22 | 22 |
| ui_demo2.c | 5 | 5 | 5 |
| ui_mfield.c | 8 | 8 | 8 |
| ui_credits.c | 3 | 3 | 3 |
| ui_menu.c | 7 | 7 | 7 |
| ui_ingame.c | 6 | 6 | 6 |
| ui_confirm.c | 8 | 8 | 8 |
| ui_setup.c | 6 | 6 | 6 |
| ui_options.c | 4 | 4 | 4 |
| ui_display.c | 4 | 4 | 4 |
| ui_sound.c | 4 | 4 | 4 |
| ui_network.c | 4 | 4 | 4 |
| ui_playermodel.c | 12 | 12 | 12 |
| ui_players.c | 23 | 23 | 23 |
| ui_playersettings.c | 11 | 11 | 11 |
| ui_preferences.c | 6 | 6 | 6 |
| ui_qmenu.c | 32 | 32 | 32 |
| ui_serverinfo.c | 6 | 6 | 6 |
| ui_servers2.c | 23 | 0 | 22 |
| ui_sparena.c | 1 | 1 | 1 |
| ui_specifyserver.c | 4 | 4 | 4 |
| ui_sppostgame.c | 12 | 12 | 12 |
| ui_splevel.c | 22 | 22 | 22 |
| ui_spskill.c | 8 | 8 | 8 |
| ui_startserver.c | 36 | 36 | 36 |
| ui_team.c | 4 | 4 | 4 |
| ui_video.c | 15 | 15 | 15 |
| ui_addbots.c | 12 | 11 | 11 |
| ui_removebots.c | 10 | 10 | 10 |
| ui_teamorders.c | 10 | 10 | 10 |
| ui_loadconfig.c | 4 | 4 | 4 |
| ui_saveconfig.c | 6 | 6 | 6 |
| ui_cdkey.c | 7 | 7 | 7 |
| ui_mods.c | 6 | 6 | 6 |
| **Итого** | **433** | **407** | **431** |

Два retail-определения были удалены в upstream. ioquake3 рисует баннер и рамку add-bot через обычные элементы меню в `UI_AddBotsMenu_Init`. Он обрабатывает не отвечающий избранный сервер в `ArenaServers_DoRefresh`, когда истекает время ожидания пинга. Оба retail-имени присутствуют в инвентарях своих файлов.

### Проверка на macOS

Из корня репозитория, при наличии поставляемых retail-PK3, выполните следующее. Для компаратора нужны Pillow и NumPy.

```sh
cargo test --workspace
cargo clippy -p q3-ui --all-targets --no-deps -- -D warnings
/usr/bin/python3 crates/q3-ui/tests/capture_menus.py ../Quake-III-Arena/build target/ui-port/report-1280
/usr/bin/python3 crates/q3-ui/tests/capture_menus.py ../Quake-III-Arena/build target/ui-port/report-640 --r-mode 0
/usr/bin/python3 crates/q3-ui/tests/capture_menus.py ../Quake-III-Arena/build target/ui-port/report-1280 --match
python crates/q3-ui/tests/compare_frames.py target/ui-port/report-1280
python crates/q3-ui/tests/compare_frames.py target/ui-port/report-640
```

Python-драйвер собирает одноразовую копию реального исполняемого файла клиента. Его тестовый ввод вызывает экспорты UI одинаково для обеих VM, игнорирует физический ввод с клавиатуры/мыши и доставляет шаг симуляции в 50 мс даже после того, как смена карты сбрасывает читерские cvar. Каждый прогон использует временный домашний каталог, `ui_cdkeychecked 1` и локальный источник браузера серверов. Внутриигровое меню открывается поверх того же кадра `four.dm_68`. Пары TGA лежат в подкаталогах `2` и `0` рядом с логами движка. Компаратор записывает `menus.png` и по одному изображению попиксельной разности, усиленному в четыре раза, для каждого экрана. SSIM использует перекрывающиеся окна 8×8 по каждому RGB-каналу и усредняется по всем окнам и каналам.

| Меню | SSIM 640×480 | Изменённых пикселей | SSIM 1280×960 | Изменённых пикселей |
|---|---:|---:|---:|---:|
| main | 1.00000000 | 0 | 1.00000000 | 0 |
| setup | 1.00000000 | 0 | 1.00000000 | 0 |
| player | 1.00000000 | 2 | 0.94564459 | 71859 |
| controls | 1.00000000 | 0 | 0.94472441 | 72974 |
| video | 0.97157196 | 4516 | 0.97871103 | 17571 |
| startserver | 1.00000000 | 0 | 1.00000000 | 0 |
| level | 1.00000000 | 0 | 1.00000000 | 0 |
| demos | 0.99929984 | 310 | 0.99913236 | 1129 |
| ingame | 1.00000000 | 0 | 1.00000000 | 0 |
| browser | 0.98071283 | 7381 | 0.98310707 | 29551 |

При 1280×960 превью игрока использует независимую от разрешения проекцию ioquake3. При 640×480 обе проекции совпадают. Изображение controls совпадает точно, а в превью настроек игрока отличаются два RGB-пикселя. Точная операция округления, ответственная за эти два пикселя, не выделена. В браузере серверов есть активный выбор master-сервера и статус сканирования из ioquake3. Страница video добавляет селектор соотношения сторон. Список демо сохраняет регистр имён файлов. Эти видимые различия сохранены.

### Сквозной матч

При всех трёх селекторах VM, равных нулю, чистый профиль попадает в меню сложности и запускает `spmap q3dm0`. Crash присоединяется. Скриптованное самоубийство клиента позволяет избежать равного счёта при лимите времени в одну минуту. Сервер отправляет postgame и показывает обоих игроков на подиуме. Кнопка меню отключается и возвращает в Choose Level. Прогон зафиксировал подиум на серверном времени 63,650 мс, результаты на 76,650 мс и меню уровней после выключения. Локальный прогон устанавливает `sv_pure 0`. При `sv_pure 1` движок отключал нативного клиента во время проверки PK3. Успешный прогон залогировал два запасных варианта звука для `sound/player/announce/UnnamedPlayer.wav` и `sound/player/crash/taunt.wav`.

### Решения по порту

- Типизированные методы `UiExport` реализуют retail-диспетчер `vmMain`. Импорты движка и владеющее состояние меню заменяют номера системных вызовов и глобальные переменные C. Строки UI сохраняют семантику символов Latin-1. Документированный инвентарь исключает spreset, specifyleague, signup, login, rankings и rankstatus.
- Аудит фреймворка по ioquake3 охватывает ограниченное форматирование print/error, раздельные масштабы viewport и границы мыши, момент выполнения консольных команд, циклические spin-контролы, прокрутку колесом, режим замены (overstrike) в полях ввода, записываемые cvar прогресса, определение полной игры, ёмкость списка имён файлов арен, арифметику процента загрузки и вторую страницу титров. Изменения в ingame и confirm — это правки C, связанные с null-указателями/приведениями типов, и они уже представлены типизированными необязательными callback-ами в Rust.
- Разбор анимаций игрока и поворот тегов, имена хостов избранного, безопасная индексация по типу сети, выбор master-сервера, повторы LAN, обработка пустого списка, выбор режима дисплея и stencil, фильтрация приказов команде, запасной вариант бота и cvar опций сервера следуют исправлениям ioquake3, описанным в соответствующих модулях.
- Страница звука нацелена на вывод CoreAudio движка с retail `s_khz` и `s_compression`. Выбор бэкенда SDL/OpenAL из ioquake3 потребовал бы этих бэкендов. Controls сохраняет retail-привязки: клиент, как и retail, резервирует Escape за меню; команда `togglemenu` из ioquake3 есть (консоль, скрипты, другие клавиши), но меню не привязывает к ней Escape.
- Импорт UI клиента выполняет автономный `EXEC_NOW ping` синхронно. Браузер серверов читает очередь пингов в том же вызове отрисовки. Откладывание команды раньше завершало обновление до того, как пинг становился видимым. Обе VM UI используют это же исправление.
- Модульные тесты покрывают переходы между экранами, виджеты редактирования, привязки, прогресс, фильтры, избранное, выбор ботов, запуск сервера, приказы команде, воспроизведение демо, файлы конфигурации и cvar дисплея. Проверены два физических размера фреймбуфера и один нативный одиночный матч. Живое обнаружение публичных master-серверов, все скины и каждая комбинация анимаций или настроек не сравнивались с retail.

### ui_main.c

| C | Rust |
|---|---|
| `vmMain` | [`impl UiExport for Ui`](src/ui_main.rs) (по одному методу на экспорт) |
| `UI_RegisterCvars` | [`ui_register_cvars`](src/ui_main.rs#L107) |
| `UI_UpdateCvars` | [`ui_update_cvars`](src/ui_main.rs#L116) |

### ui_gameinfo.c

| C | Rust |
|---|---|
| `UI_Alloc` | [`alloc`](src/gameinfo.rs#L36) |
| `UI_InitMemory` | [`init_memory`](src/gameinfo.rs#L46) |
| `UI_ParseInfos` | [`parse_infos`](src/gameinfo.rs#L52) |
| `UI_LoadArenasFromFile` | [`ui_load_arenas_from_file`](src/gameinfo.rs#L129) |
| `UI_LoadArenas` | [`ui_load_arenas`](src/gameinfo.rs#L140) |
| `UI_GetArenaInfoByNumber` | [`ui_get_arena_info_by_number`](src/gameinfo.rs#L224) |
| `UI_GetArenaInfoByMap` | [`ui_get_arena_info_by_map`](src/gameinfo.rs#L241) |
| `UI_GetSpecialArenaInfo` | [`ui_get_special_arena_info`](src/gameinfo.rs#L246) |
| `UI_LoadBotsFromFile` | [`ui_load_bots_from_file`](src/gameinfo.rs#L251) |
| `UI_LoadBots` | [`ui_load_bots`](src/gameinfo.rs#L264) |
| `UI_GetBotInfoByNumber` | [`ui_get_bot_info_by_number`](src/gameinfo.rs#L290) |
| `UI_GetBotInfoByName` | [`ui_get_bot_info_by_name`](src/gameinfo.rs#L300) |
| `UI_GetBestScore` | [`ui_get_best_score`](src/gameinfo.rs#L308) |
| `UI_SetBestScore` | [`ui_set_best_score`](src/gameinfo.rs#L336) |
| `UI_LogAwardData` | [`ui_log_award_data`](src/gameinfo.rs#L364) |
| `UI_GetAwardLevel` | [`ui_get_award_level`](src/gameinfo.rs#L384) |
| `UI_TierCompleted` | [`ui_tier_completed`](src/gameinfo.rs#L391) |
| `UI_ShowTierVideo` | [`ui_show_tier_video`](src/gameinfo.rs#L419) |
| `UI_CanShowTierVideo` | [`ui_can_show_tier_video`](src/gameinfo.rs#L438) |
| `UI_GetCurrentGame` | [`ui_get_current_game`](src/gameinfo.rs#L452) |
| `UI_NewGame` | [`ui_new_game`](src/gameinfo.rs#L475) |
| `UI_GetNumArenas` | [`ui_get_num_arenas`](src/gameinfo.rs#L483) |
| `UI_GetNumSPArenas` | [`ui_get_num_sp_arenas`](src/gameinfo.rs#L488) |
| `UI_GetNumSPTiers` | [`ui_get_num_sp_tiers`](src/gameinfo.rs#L493) |
| `UI_GetNumBots` | [`ui_get_num_bots`](src/gameinfo.rs#L498) |
| `UI_SPUnlock_f` | [`ui_sp_unlock_f`](src/gameinfo.rs#L503) |
| `UI_SPUnlockMedals_f` | [`ui_sp_unlock_medals_f`](src/gameinfo.rs#L526) |
| `UI_InitGameinfo` | [`ui_init_gameinfo`](src/gameinfo.rs#L540) |

### ui_atoms.c

| C | Rust |
|---|---|
| `Com_Error` | [`com_error`](src/atoms.rs#L14) |
| `Com_Printf` | [`com_printf`](src/atoms.rs#L19) |
| `UI_ClampCvar` | [`ui_clamp_cvar`](src/atoms.rs#L24) |
| `UI_StartDemoLoop` | [`ui_start_demo_loop`](src/atoms.rs#L35) |
| `UI_PushMenu` | [`ui_push_menu`](src/atoms.rs#L40) |
| `UI_PopMenu` | [`ui_pop_menu`](src/atoms.rs#L77) |
| `UI_ForceMenuOff` | [`ui_force_menu_off`](src/atoms.rs#L94) |
| `UI_LerpColor` | [`ui_lerp_color`](src/atoms.rs#L106) |
| `UI_DrawBannerString2` | [`draw_banner_string2`](src/atoms.rs#L264) |
| `UI_DrawBannerString` | [`draw_banner_string`](src/atoms.rs#L292) |
| `UI_ProportionalStringWidth` | [`ui_proportional_string_width`](src/atoms.rs#L237) |
| `UI_DrawProportionalString2` | [`draw_proportional_string2`](src/atoms.rs#L321) |
| `UI_ProportionalSizeScale` | [`ui_proportional_size_scale`](src/atoms.rs#L250) |
| `UI_DrawProportionalString` | [`draw_proportional_string`](src/atoms.rs#L360) |
| `UI_DrawProportionalString_AutoWrapped` | [`draw_proportional_string_auto_wrapped`](src/atoms.rs#L402) |
| `UI_DrawString2` | [`draw_string2`](src/atoms.rs#L467) |
| `UI_DrawString` | [`draw_string`](src/atoms.rs#L507) |
| `UI_DrawChar` | [`draw_char`](src/atoms.rs#L546) |
| `UI_IsFullscreen` | [`ui_is_fullscreen`](src/atoms.rs#L625) |
| `NeedCDAction` | [`need_cd_action`](src/atoms.rs#L635) |
| `NeedCDKeyAction` | [`need_cd_key_action`](src/atoms.rs#L643) |
| `UI_SetActiveMenu` | [`ui_set_active_menu`](src/atoms.rs#L652) |
| `UI_KeyEvent` | [`ui_key_event`](src/atoms.rs#L678) |
| `UI_MouseEvent` | [`ui_mouse_event`](src/atoms.rs#L698) |
| `UI_Argv` | [`ui_argv`](src/atoms.rs#L750) |
| `UI_Cvar_VariableString` | [`ui_cvar_variable_string`](src/atoms.rs#L755) |
| `UI_Cache_f` | [`ui_cache_f`](src/atoms.rs#L760) |
| `UI_ConsoleCommand` | [`ui_console_command`](src/atoms.rs#L795) |
| `UI_Shutdown` | [`ui_shutdown`](src/atoms.rs#L847) |
| `UI_Init` | [`ui_init`](src/atoms.rs#L853) |
| `UI_AdjustFrom640` | [`adjust_from_640`](src/atoms.rs#L259) |
| `UI_DrawNamedPic` | [`draw_named_pic`](src/atoms.rs#L552) |
| `UI_DrawHandlePic` | [`draw_handle_pic`](src/atoms.rs#L560) |
| `UI_FillRect` | [`fill_rect`](src/atoms.rs#L581) |
| `UI_DrawRect` | [`draw_rect`](src/atoms.rs#L589) |
| `UI_SetColor` | [`ui_set_color`](src/atoms.rs#L615) |
| `UI_UpdateScreen` | [`ui_update_screen`](src/atoms.rs#L620) |
| `UI_Refresh` | [`ui_refresh`](src/atoms.rs#L883) |
| `UI_DrawTextBox` | [`draw_text_box`](src/atoms.rs#L601) |
| `UI_CursorInRect` | [`cursor_in_rect`](src/atoms.rs#L609) |

### ui_cinematics.c

| C | Rust |
|---|---|
| `UI_CinematicsMenu_BackEvent` | [`ui_cinematics_menu_back_event`](src/cinematics.rs#L34) |
| `UI_CinematicsMenu_Event` | [`ui_cinematics_menu_event`](src/cinematics.rs#L42) |
| `UI_CinematicsMenu_Init` | [`ui_cinematics_menu_init`](src/cinematics.rs#L59) |
| `UI_CinematicsMenu_Cache` | [`ui_cinematics_menu_cache`](src/cinematics.rs#L124) |
| `UI_CinematicsMenu` | [`ui_cinematics_menu`](src/cinematics.rs#L132) |
| `UI_CinematicsMenu_f` | [`ui_cinematics_menu_f`](src/cinematics.rs#L141) |

### ui_connect.c

| C | Rust |
|---|---|
| `UI_ReadableSize` | [`ui_readable_size`](src/connect.rs#L25) |
| `UI_PrintTime` | [`ui_print_time`](src/connect.rs#L43) |
| `UI_DisplayDownloadInfo` | [`ui_display_download_info`](src/connect.rs#L56) |
| `UI_DrawConnectScreen` | [`ui_draw_connect_screen`](src/connect.rs#L126) |
| `UI_KeyConnect` | [`ui_key_connect`](src/connect.rs#L182) |

### ui_controls2.c

| C | Rust |
|---|---|
| `Controls_InitCvars` | [`controls_init_cvars`](src/controls2.rs#L353) |
| `Controls_GetCvarDefault` | [`controls_get_cvar_default`](src/controls2.rs#L373) |
| `Controls_GetCvarValue` | [`controls_get_cvar_value`](src/controls2.rs#L378) |
| `Controls_UpdateModel` | [`controls_update_model`](src/controls2.rs#L383) |
| `Controls_Update` | [`controls_update`](src/controls2.rs#L447) |
| `Controls_DrawKeyBinding` | [`controls_draw_key_binding`](src/controls2.rs#L528) |
| `Controls_StatusBar` | [`controls_status_bar`](src/controls2.rs#L597) |
| `Controls_DrawPlayer` | [`controls_draw_player`](src/controls2.rs#L604) |
| `Controls_GetKeyAssignment` | [`controls_get_key_assignment`](src/controls2.rs#L622) |
| `Controls_GetConfig` | [`controls_get_config`](src/controls2.rs#L644) |
| `Controls_SetConfig` | [`controls_set_config`](src/controls2.rs#L674) |
| `Controls_SetDefaults` | [`controls_set_defaults`](src/controls2.rs#L706) |
| `Controls_MenuKey` | [`controls_menu_key`](src/controls2.rs#L734) |
| `Controls_ResetDefaults_Action` | [`controls_reset_defaults_action`](src/controls2.rs#L818) |
| `Controls_ResetDefaults_Draw` | [`controls_reset_defaults_draw`](src/controls2.rs#L830) |
| `Controls_MenuEvent` | [`controls_menu_event`](src/controls2.rs#L839) |
| `Controls_ActionEvent` | [`controls_action_event`](src/controls2.rs#L890) |
| `Controls_InitModel` | [`controls_init_model`](src/controls2.rs#L904) |
| `Controls_InitWeapons` | [`controls_init_weapons`](src/controls2.rs#L914) |
| `Controls_MenuInit` | [`controls_menu_init`](src/controls2.rs#L984) |
| `Controls_Cache` | [`controls_cache`](src/controls2.rs#L1100) |
| `UI_ControlsMenu` | [`ui_controls_menu`](src/controls2.rs#L1109) |

### ui_demo2.c

| C | Rust |
|---|---|
| `Demos_MenuEvent` | [`demos_menu_event`](src/demo2.rs#L49) |
| `UI_DemosMenu_Key` | [`ui_demos_menu_key`](src/demo2.rs#L76) |
| `Demos_MenuInit` | [`demos_menu_init`](src/demo2.rs#L98) |
| `Demos_Cache` | [`demos_cache`](src/demo2.rs#L189) |
| `UI_DemosMenu` | [`ui_demos_menu`](src/demo2.rs#L199) |

### ui_mfield.c

| C | Rust |
|---|---|
| `MField_Draw` | [`mfield_draw`](src/mfield.rs#L14) |
| `MField_Paste` | [`mfield_paste`](src/mfield.rs#L83) |
| `MField_KeyDownEvent` | [`mfield_key_down_event`](src/mfield.rs#L95) |
| `MField_CharEvent` | [`mfield_char_event`](src/mfield.rs#L158) |
| `MField_Clear` | [`mfield_clear`](src/mfield.rs#L234) |
| `MenuField_Init` | [`menu_field_init`](src/mfield.rs#L241) |
| `MenuField_Draw` | [`menu_field_draw`](src/mfield.rs#L263) |
| `MenuField_Key` | [`menu_field_key`](src/mfield.rs#L308) |

### ui_credits.c

| C | Rust |
|---|---|
| `UI_CreditMenu_Key` | [`ui_credit_menu_key`](src/credits.rs#L19) |
| `UI_CreditMenu_Draw` | [`ui_credit_menu_draw`](src/credits.rs#L83) |
| `UI_CreditMenu` | [`ui_credit_menu`](src/credits.rs#L123) |

### ui_menu.c

| C | Rust |
|---|---|
| `MainMenu_ExitAction` | [`main_menu_exit_action`](src/menu.rs#L35) |
| `Main_MenuEvent` | [`main_menu_event`](src/menu.rs#L44) |
| `MainMenu_Cache` | [`main_menu_cache`](src/menu.rs#L67) |
| `ErrorMessage_Key` | [`error_message_key`](src/menu.rs#L73) |
| `Main_MenuDraw` | [`main_menu_draw`](src/menu.rs#L80) |
| `UI_TeamArenaExists` | [`ui_team_arena_exists`](src/menu.rs#L155) |
| `UI_MainMenu` | [`ui_main_menu`](src/menu.rs#L165) |

### ui_ingame.c

| C | Rust |
|---|---|
| `InGame_RestartAction` | [`in_game_restart_action`](src/ingame.rs#L33) |
| `InGame_QuitAction` | [`in_game_quit_action`](src/ingame.rs#L44) |
| `InGame_Event` | [`in_game_event`](src/ingame.rs#L53) |
| `InGame_MenuInit` | [`in_game_menu_init`](src/ingame.rs#L77) |
| `InGame_Cache` | [`in_game_cache`](src/ingame.rs#L145) |
| `UI_InGameMenu` | [`ui_in_game_menu`](src/ingame.rs#L151) |

### ui_confirm.c

| C | Rust |
|---|---|
| `ConfirmMenu_Event` | [`confirm_menu_event`](src/confirm.rs#L37) |
| `ConfirmMenu_Key` | [`confirm_menu_key`](src/confirm.rs#L53) |
| `MessageMenu_Draw` | [`message_menu_draw`](src/confirm.rs#L72) |
| `ConfirmMenu_Draw` | [`confirm_menu_draw`](src/confirm.rs#L90) |
| `ConfirmMenu_Cache` | [`confirm_menu_cache`](src/confirm.rs#L105) |
| `UI_ConfirmMenu_Style` | [`ui_confirm_menu_style`](src/confirm.rs#L126) |
| `UI_ConfirmMenu` | [`ui_confirm_menu`](src/confirm.rs#L169) |
| `UI_Message` | [`ui_message`](src/confirm.rs#L181) |

### ui_setup.c

| C | Rust |
|---|---|
| `Setup_ResetDefaults_Action` | [`setup_reset_defaults_action`](src/setup.rs#L31) |
| `Setup_ResetDefaults_Draw` | [`setup_reset_defaults_draw`](src/setup.rs#L42) |
| `UI_SetupMenu_Event` | [`ui_setup_menu_event`](src/setup.rs#L51) |
| `UI_SetupMenu_Init` | [`ui_setup_menu_init`](src/setup.rs#L75) |
| `UI_SetupMenu_Cache` | [`ui_setup_menu_cache`](src/setup.rs#L151) |
| `UI_SetupMenu` | [`ui_setup_menu`](src/setup.rs#L159) |

### ui_options.c

| C | Rust |
|---|---|
| `Options_Event` | [`options_event`](src/options.rs#L29) |
| `SystemConfig_Cache` | [`system_config_cache`](src/options.rs#L45) |
| `Options_MenuInit` | [`options_menu_init`](src/options.rs#L54) |
| `UI_SystemConfigMenu` | [`ui_system_config_menu`](src/options.rs#L120) |

### ui_display.c

| C | Rust |
|---|---|
| `UI_DisplayOptionsMenu_Event` | [`ui_display_options_menu_event`](src/display.rs#L32) |
| `UI_DisplayOptionsMenu_Init` | [`ui_display_options_menu_init`](src/display.rs#L65) |
| `UI_DisplayOptionsMenu_Cache` | [`ui_display_options_menu_cache`](src/display.rs#L152) |
| `UI_DisplayOptionsMenu` | [`ui_display_options_menu`](src/display.rs#L161) |

### ui_sound.c

| C | Rust |
|---|---|
| `UI_SoundOptionsMenu_Event` | [`ui_sound_options_menu_event`](src/sound.rs#L43) |
| `UI_SoundOptionsMenu_Init` | [`ui_sound_options_menu_init`](src/sound.rs#L88) |
| `UI_SoundOptionsMenu_Cache` | [`ui_sound_options_menu_cache`](src/sound.rs#L186) |
| `UI_SoundOptionsMenu` | [`ui_sound_options_menu`](src/sound.rs#L195) |

### ui_network.c

| C | Rust |
|---|---|
| `UI_NetworkOptionsMenu_Event` | [`ui_network_options_menu_event`](src/network.rs#L33) |
| `UI_NetworkOptionsMenu_Init` | [`ui_network_options_menu_init`](src/network.rs#L67) |
| `UI_NetworkOptionsMenu_Cache` | [`ui_network_options_menu_cache`](src/network.rs#L159) |
| `UI_NetworkOptionsMenu` | [`ui_network_options_menu`](src/network.rs#L168) |

### ui_playermodel.c

| C | Rust |
|---|---|
| `PlayerModel_UpdateGrid` | [`player_model_update_grid`](src/playermodel.rs#L87) |
| `PlayerModel_UpdateModel` | [`player_model_update_model`](src/playermodel.rs#L138) |
| `PlayerModel_SaveChanges` | [`player_model_save_changes`](src/playermodel.rs#L163) |
| `PlayerModel_MenuEvent` | [`player_model_menu_event`](src/playermodel.rs#L172) |
| `PlayerModel_MenuKey` | [`player_model_menu_key`](src/playermodel.rs#L200) |
| `PlayerModel_PicEvent` | [`player_model_pic_event`](src/playermodel.rs#L285) |
| `PlayerModel_DrawPlayer` | [`player_model_draw_player`](src/playermodel.rs#L323) |
| `PlayerModel_BuildList` | [`player_model_build_list`](src/playermodel.rs#L348) |
| `PlayerModel_SetMenuItems` | [`player_model_set_menu_items`](src/playermodel.rs#L402) |
| `PlayerModel_MenuInit` | [`player_model_menu_init`](src/playermodel.rs#L437) |
| `PlayerModel_Cache` | [`player_model_cache`](src/playermodel.rs#L582) |
| `UI_PlayerModelMenu` | [`ui_player_model_menu`](src/playermodel.rs#L595) |

### ui_players.c

| C | Rust |
|---|---|
| `UI_PlayerInfo_SetWeapon` | [`ui_player_info_set_weapon`](src/players.rs#L168) |
| `UI_ForceLegsAnim` | [`ui_force_legs_anim`](src/players.rs#L227) |
| `UI_SetLegsAnim` | [`ui_set_legs_anim`](src/players.rs#L236) |
| `UI_ForceTorsoAnim` | [`ui_force_torso_anim`](src/players.rs#L245) |
| `UI_SetTorsoAnim` | [`ui_set_torso_anim`](src/players.rs#L258) |
| `UI_TorsoSequencing` | [`ui_torso_sequencing`](src/players.rs#L268) |
| `UI_LegsSequencing` | [`ui_legs_sequencing`](src/players.rs#L304) |
| `UI_PositionEntityOnTag` | [`ui_position_entity_on_tag`](src/players.rs#L345) |
| `UI_PositionRotatedEntityOnTag` | [`ui_position_rotated_entity_on_tag`](src/players.rs#L370) |
| `UI_SetLerpFrameAnimation` | [`ui_set_lerp_frame_animation`](src/players.rs#L391) |
| `UI_RunLerpFrame` | [`ui_run_lerp_frame`](src/players.rs#L415) |
| `UI_PlayerAnimation` | [`ui_player_animation`](src/players.rs#L491) |
| `UI_SwingAngles` | [`ui_swing_angles`](src/players.rs#L527) |
| `UI_MovedirAdjustment` | [`ui_movedir_adjustment`](src/players.rs#L587) |
| `UI_PlayerAngles` | [`ui_player_angles`](src/players.rs#L625) |
| `UI_PlayerFloatSprite` | [`ui_player_float_sprite`](src/players.rs#L680) |
| `UI_MachinegunSpinAngle` | [`ui_machinegun_spin_angle`](src/players.rs#L691) |
| `UI_DrawPlayer` | [`ui_draw_player`](src/players.rs#L732) |
| `UI_RegisterClientSkin` | [`ui_register_client_skin`](src/players.rs#L941) |
| `UI_ParseAnimationFile` | [`ui_parse_animation_file`](src/players.rs#L967) |
| `UI_RegisterClientModelname` | [`ui_register_client_modelname`](src/players.rs#L1108) |
| `UI_PlayerInfo_SetModel` | [`ui_player_info_set_model`](src/players.rs#L1172) |
| `UI_PlayerInfo_SetInfo` | [`ui_player_info_set_info`](src/players.rs#L1190) |

### ui_playersettings.c

| C | Rust |
|---|---|
| `PlayerSettings_DrawName` | [`player_settings_draw_name`](src/playersettings.rs#L74) |
| `PlayerSettings_DrawHandicap` | [`player_settings_draw_handicap`](src/playersettings.rs#L131) |
| `PlayerSettings_DrawEffects` | [`player_settings_draw_effects`](src/playersettings.rs#L150) |
| `PlayerSettings_DrawPlayer` | [`player_settings_draw_player`](src/playersettings.rs#L180) |
| `PlayerSettings_SaveChanges` | [`player_settings_save_changes`](src/playersettings.rs#L210) |
| `PlayerSettings_MenuKey` | [`player_settings_menu_key`](src/playersettings.rs#L226) |
| `PlayerSettings_SetMenuItems` | [`player_settings_set_menu_items`](src/playersettings.rs#L234) |
| `PlayerSettings_MenuEvent` | [`player_settings_menu_event`](src/playersettings.rs#L275) |
| `PlayerSettings_MenuInit` | [`player_settings_menu_init`](src/playersettings.rs#L300) |
| `PlayerSettings_Cache` | [`player_settings_cache`](src/playersettings.rs#L419) |
| `UI_PlayerSettingsMenu` | [`ui_player_settings_menu`](src/playersettings.rs#L440) |

### ui_preferences.c

| C | Rust |
|---|---|
| `Preferences_SetMenuItems` | [`preferences_set_menu_items`](src/preferences.rs#L58) |
| `Preferences_Event` | [`preferences_event`](src/preferences.rs#L78) |
| `Crosshair_Draw` | [`crosshair_draw`](src/preferences.rs#L112) |
| `Preferences_MenuInit` | [`preferences_menu_init`](src/preferences.rs#L157) |
| `Preferences_Cache` | [`preferences_cache`](src/preferences.rs#L281) |
| `UI_PreferencesMenu` | [`ui_preferences_menu`](src/preferences.rs#L294) |

### ui_qmenu.c

| C | Rust |
|---|---|
| `Text_Init` | [`text_init`](src/qmenu.rs#L20) |
| `Text_Draw` | [`text_draw`](src/qmenu.rs#L25) |
| `BText_Init` | [`btext_init`](src/qmenu.rs#L39) |
| `BText_Draw` | [`btext_draw`](src/qmenu.rs#L44) |
| `PText_Init` | [`ptext_init`](src/qmenu.rs#L52) |
| `PText_Draw` | [`ptext_draw`](src/qmenu.rs#L77) |
| `Bitmap_Init` | [`bitmap_init`](src/qmenu.rs#L96) |
| `Bitmap_Draw` | [`bitmap_draw`](src/qmenu.rs#L121) |
| `Action_Init` | [`action_init`](src/qmenu.rs#L195) |
| `Action_Draw` | [`action_draw`](src/qmenu.rs#L207) |
| `RadioButton_Init` | [`radio_button_init`](src/qmenu.rs#L234) |
| `RadioButton_Key` | [`radio_button_key`](src/qmenu.rs#L245) |
| `RadioButton_Draw` | [`radio_button_draw`](src/qmenu.rs#L264) |
| `Slider_Init` | [`slider_init`](src/qmenu.rs#L305) |
| `Slider_Key` | [`slider_key`](src/qmenu.rs#L316) |
| `Slider_Draw` | [`slider_draw`](src/qmenu.rs#L363) |
| `SpinControl_Init` | [`spin_control_init`](src/qmenu.rs#L400) |
| `SpinControl_Key` | [`spin_control_key`](src/qmenu.rs#L415) |
| `SpinControl_Draw` | [`spin_control_draw`](src/qmenu.rs#L445) |
| `ScrollList_Init` | [`scroll_list_init`](src/qmenu.rs#L483) |
| `ScrollList_Key` | [`scroll_list_key`](src/qmenu.rs#L514) |
| `ScrollList_Draw` | [`scroll_list_draw`](src/qmenu.rs#L766) |
| `Menu_AddItem` | [`add_item`](src/qmenu.rs#L817) |
| `Menu_CursorMoved` | [`menu_cursor_moved`](src/qmenu.rs#L910) |
| `Menu_SetCursor` | [`menu_set_cursor`](src/qmenu.rs#L930) |
| `Menu_SetCursorToItem` | [`menu_set_cursor_to_item`](src/qmenu.rs#L946) |
| `Menu_AdjustCursor` | [`adjust_cursor`](src/qmenu.rs#L851) |
| `Menu_Draw` | [`menu_draw`](src/qmenu.rs#L977) |
| `Menu_ItemAtCursor` | [`menu_item_at_cursor`](src/qmenu.rs#L1018) |
| `Menu_ActivateItem` | [`menu_activate_item`](src/qmenu.rs#L1023) |
| `Menu_DefaultKey` | [`menu_default_key`](src/qmenu.rs#L1038) |
| `Menu_Cache` | [`menu_cache`](src/qmenu.rs#L1140) |

### ui_serverinfo.c

| C | Rust |
|---|---|
| `Favorites_Add` | [`favorites_add`](src/serverinfo.rs#L35) |
| `ServerInfo_Event` | [`server_info_event`](src/serverinfo.rs#L61) |
| `ServerInfo_MenuDraw` | [`server_info_menu_draw`](src/serverinfo.rs#L88) |
| `ServerInfo_MenuKey` | [`server_info_menu_key`](src/serverinfo.rs#L104) |
| `ServerInfo_Cache` | [`server_info_cache`](src/serverinfo.rs#L109) |
| `UI_ServerInfoMenu` | [`ui_server_info_menu`](src/serverinfo.rs#L118) |

### ui_servers2.c

| C | Rust |
|---|---|
| `ArenaServers_MaxPing` | [`arena_servers_max_ping`](src/servers2.rs#L70) |
| `ArenaServers_Compare` | [`arena_servers_compare`](src/servers2.rs#L75) |
| `ArenaServers_Go` | [`arena_servers_go`](src/servers2.rs#L96) |
| `ArenaServers_UpdatePicture` | [`arena_servers_update_picture`](src/servers2.rs#L106) |
| `ArenaServers_UpdateMenu` | [`arena_servers_update_menu`](src/servers2.rs#L114) |
| `ArenaServers_Remove` | [`arena_servers_remove`](src/servers2.rs#L217) |
| `ArenaServers_Insert` | [`arena_servers_insert`](src/servers2.rs#L233) |
| `ArenaServers_InsertFavorites` | Удалена в ioq3. Не отвечающие избранные серверы помечаются, когда истекает их пинг, в `arena_servers_do_refresh`. |
| `ArenaServers_LoadFavorites` | [`arena_servers_load_favorites`](src/servers2.rs#L286) |
| `ArenaServers_StopRefresh` | [`arena_servers_stop_refresh`](src/servers2.rs#L315) |
| `ArenaServers_DoRefresh` | [`arena_servers_do_refresh`](src/servers2.rs#L331) |
| `ArenaServers_StartRefresh` | [`arena_servers_start_refresh`](src/servers2.rs#L414) |
| `ArenaServers_SaveChanges` | [`arena_servers_save_changes`](src/servers2.rs#L450) |
| `ArenaServers_Sort` | [`arena_servers_sort`](src/servers2.rs#L460) |
| `ArenaServers_SetType` | [`arena_servers_set_type`](src/servers2.rs#L468) |
| `Punkbuster_ConfirmEnable` | [`punkbuster_confirm_enable`](src/servers2.rs#L494) |
| `Punkbuster_ConfirmDisable` | [`punkbuster_confirm_disable`](src/servers2.rs#L503) |
| `ArenaServers_Event` | [`arena_servers_event`](src/servers2.rs#L522) |
| `ArenaServers_MenuDraw` | [`arena_servers_menu_draw`](src/servers2.rs#L594) |
| `ArenaServers_MenuKey` | [`arena_servers_menu_key`](src/servers2.rs#L602) |
| `ArenaServers_MenuInit` | [`arena_servers_menu_init`](src/servers2.rs#L641) |
| `ArenaServers_Cache` | [`arena_servers_cache`](src/servers2.rs#L1078) |
| `UI_ArenaServersMenu` | [`ui_arena_servers_menu`](src/servers2.rs#L1101) |

### ui_sparena.c

| C | Rust |
|---|---|
| `UI_SPArena_Start` | [`ui_sp_arena_start`](src/sparena.rs#L19) |

### ui_specifyserver.c

| C | Rust |
|---|---|
| `SpecifyServer_Event` | [`specify_server_event`](src/specifyserver.rs#L41) |
| `SpecifyServer_MenuInit` | [`specify_server_menu_init`](src/specifyserver.rs#L76) |
| `SpecifyServer_Cache` | [`specify_server_cache`](src/specifyserver.rs#L174) |
| `UI_SpecifyServerMenu` | [`ui_specify_server_menu`](src/specifyserver.rs#L183) |

### ui_sppostgame.c

| C | Rust |
|---|---|
| `UI_SPPostgameMenu_AgainEvent` | [`ui_sp_postgame_menu_again_event`](src/sppostgame.rs#L92) |
| `UI_SPPostgameMenu_NextEvent` | [`ui_sp_postgame_menu_next_event`](src/sppostgame.rs#L102) |
| `UI_SPPostgameMenu_MenuEvent` | [`ui_sp_postgame_menu_menu_event`](src/sppostgame.rs#L128) |
| `UI_SPPostgameMenu_MenuKey` | [`ui_sp_postgame_menu_menu_key`](src/sppostgame.rs#L139) |
| `UI_SPPostgameMenu_DrawAwardsMedals` | [`ui_sp_postgame_menu_draw_awards_medals`](src/sppostgame.rs#L169) |
| `UI_SPPostgameMenu_DrawAwardsPresentation` | [`ui_sp_postgame_menu_draw_awards_presentation`](src/sppostgame.rs#L195) |
| `UI_SPPostgameMenu_MenuDrawScoreLine` | [`ui_sp_postgame_menu_menu_draw_score_line`](src/sppostgame.rs#L225) |
| `UI_SPPostgameMenu_MenuDraw` | [`ui_sp_postgame_menu_menu_draw`](src/sppostgame.rs#L247) |
| `UI_SPPostgameMenu_Cache` | [`ui_sp_postgame_menu_cache`](src/sppostgame.rs#L342) |
| `UI_SPPostgameMenu_Init` | [`ui_sp_postgame_menu_init`](src/sppostgame.rs#L362) |
| `Prepname` | [`prepname`](src/sppostgame.rs#L397) |
| `UI_SPPostgameMenu_f` | [`ui_sp_postgame_menu_f`](src/sppostgame.rs#L411) |

### ui_splevel.c

| C | Rust |
|---|---|
| `PlayerIcon` | [`player_icon`](src/splevel.rs#L98) |
| `PlayerIconHandle` | [`player_icon_handle`](src/splevel.rs#L117) |
| `UI_SPLevelMenu_SetBots` | [`ui_sp_level_menu_set_bots`](src/splevel.rs#L124) |
| `UI_SPLevelMenu_SetMenuArena` | [`ui_sp_level_menu_set_menu_arena`](src/splevel.rs#L171) |
| `UI_SPLevelMenu_SetMenuItems` | [`ui_sp_level_menu_set_menu_items`](src/splevel.rs#L233) |
| `UI_SPLevelMenu_ResetDraw` | [`ui_sp_level_menu_reset_draw`](src/splevel.rs#L294) |
| `UI_SPLevelMenu_ResetAction` | [`ui_sp_level_menu_reset_action`](src/splevel.rs#L315) |
| `UI_SPLevelMenu_ResetEvent` | [`ui_sp_level_menu_reset_event`](src/splevel.rs#L335) |
| `UI_SPLevelMenu_LevelEvent` | [`ui_sp_level_menu_level_event`](src/splevel.rs#L350) |
| `UI_SPLevelMenu_LeftArrowEvent` | [`ui_sp_level_menu_left_arrow_event`](src/splevel.rs#L370) |
| `UI_SPLevelMenu_RightArrowEvent` | [`ui_sp_level_menu_right_arrow_event`](src/splevel.rs#L389) |
| `UI_SPLevelMenu_PlayerEvent` | [`ui_sp_level_menu_player_event`](src/splevel.rs#L408) |
| `UI_SPLevelMenu_AwardEvent` | [`ui_sp_level_menu_award_event`](src/splevel.rs#L417) |
| `UI_SPLevelMenu_NextEvent` | [`ui_sp_level_menu_next_event`](src/splevel.rs#L427) |
| `UI_SPLevelMenu_BackEvent` | [`ui_sp_level_menu_back_event`](src/splevel.rs#L445) |
| `UI_SPLevelMenu_CustomEvent` | [`ui_sp_level_menu_custom_event`](src/splevel.rs#L458) |
| `UI_SPLevelMenu_MenuDraw` | [`ui_sp_level_menu_menu_draw`](src/splevel.rs#L467) |
| `UI_SPLevelMenu_Cache` | [`ui_sp_level_menu_cache`](src/splevel.rs#L598) |
| `UI_SPLevelMenu_Init` | [`ui_sp_level_menu_init`](src/splevel.rs#L643) |
| `UI_SPLevelMenu` | [`ui_sp_level_menu`](src/splevel.rs#L860) |
| `UI_SPLevelMenu_f` | [`ui_sp_level_menu_f`](src/splevel.rs#L902) |
| `UI_SPLevelMenu_ReInit` | [`ui_sp_level_menu_reinit`](src/splevel.rs#L909) |

### ui_spskill.c

| C | Rust |
|---|---|
| `SetSkillColor` | [`set_skill_color`](src/spskill.rs#L49) |
| `UI_SPSkillMenu_SkillEvent` | [`ui_sp_skill_menu_skill_event`](src/spskill.rs#L57) |
| `UI_SPSkillMenu_FightEvent` | [`ui_sp_skill_menu_fight_event`](src/spskill.rs#L81) |
| `UI_SPSkillMenu_BackEvent` | [`ui_sp_skill_menu_back_event`](src/spskill.rs#L91) |
| `UI_SPSkillMenu_Key` | [`ui_sp_skill_menu_key`](src/spskill.rs#L101) |
| `UI_SPSkillMenu_Cache` | [`ui_sp_skill_menu_cache`](src/spskill.rs#L109) |
| `UI_SPSkillMenu_Init` | [`ui_sp_skill_menu_init`](src/spskill.rs#L123) |
| `UI_SPSkillMenu` | [`ui_sp_skill_menu`](src/spskill.rs#L249) |

### ui_startserver.c

| C | Rust |
|---|---|
| `GametypeBits` | [`gametype_bits`](src/startserver.rs#L208) |
| `StartServer_Update` | [`start_server_update`](src/startserver.rs#L254) |
| `StartServer_MapEvent` | [`start_server_map_event`](src/startserver.rs#L324) |
| `StartServer_GametypeEvent` | [`start_server_gametype_event`](src/startserver.rs#L336) |
| `StartServer_MenuEvent` | [`start_server_menu_event`](src/startserver.rs#L371) |
| `StartServer_LevelshotDraw` | [`start_server_levelshot_draw`](src/startserver.rs#L406) |
| `StartServer_MenuInit` | [`start_server_menu_init`](src/startserver.rs#L455) |
| `StartServer_Cache` | [`start_server_cache`](src/startserver.rs#L631) |
| `UI_StartServerMenu` | [`ui_start_server_menu`](src/startserver.rs#L663) |
| `BotAlreadySelected` | [`bot_already_selected`](src/startserver.rs#L725) |
| `ServerOptions_Start` | [`server_options_start`](src/startserver.rs#L749) |
| `ServerOptions_InitPlayerItems` | [`server_options_init_player_items`](src/startserver.rs#L852) |
| `ServerOptions_SetPlayerItems` | [`server_options_set_player_items`](src/startserver.rs#L900) |
| `ServerOptions_Event` | [`server_options_event`](src/startserver.rs#L938) |
| `ServerOptions_PlayerNameEvent` | [`server_options_player_name_event`](src/startserver.rs#L970) |
| `ServerOptions_StatusBar` | [`server_options_status_bar`](src/startserver.rs#L981) |
| `ServerOptions_LevelshotDraw` | [`server_options_levelshot_draw`](src/startserver.rs#L987) |
| `ServerOptions_InitBotNames` | [`server_options_init_bot_names`](src/startserver.rs#L1022) |
| `ServerOptions_SetMenuItems` | [`server_options_set_menu_items`](src/startserver.rs#L1101) |
| `PlayerName_Draw` | [`player_name_draw`](src/startserver.rs#L1164) |
| `ServerOptions_MenuInit` | [`server_options_menu_init`](src/startserver.rs#L1213) |
| `ServerOptions_Cache` | [`server_options_cache`](src/startserver.rs#L1471) |
| `UI_ServerOptionsMenu` | [`ui_server_options_menu`](src/startserver.rs#L1486) |
| `UI_BotSelectMenu_SortCompare` | [`ui_bot_select_menu_sort_compare`](src/startserver.rs#L1505) |
| `UI_BotSelectMenu_BuildList` | [`ui_bot_select_menu_build_list`](src/startserver.rs#L1516) |
| `ServerPlayerIcon` | [`server_player_icon`](src/startserver.rs#L1535) |
| `UI_BotSelectMenu_UpdateGrid` | [`ui_bot_select_menu_update_grid`](src/startserver.rs#L1551) |
| `UI_BotSelectMenu_Default` | [`ui_bot_select_menu_default`](src/startserver.rs#L1614) |
| `UI_BotSelectMenu_LeftEvent` | [`ui_bot_select_menu_left_event`](src/startserver.rs#L1638) |
| `UI_BotSelectMenu_RightEvent` | [`ui_bot_select_menu_right_event`](src/startserver.rs#L1652) |
| `UI_BotSelectMenu_BotEvent` | [`ui_bot_select_menu_bot_event`](src/startserver.rs#L1666) |
| `UI_BotSelectMenu_BackEvent` | [`ui_bot_select_menu_back_event`](src/startserver.rs#L1687) |
| `UI_BotSelectMenu_SelectEvent` | [`ui_bot_select_menu_select_event`](src/startserver.rs#L1695) |
| `UI_BotSelectMenu_Cache` | [`ui_bot_select_menu_cache`](src/startserver.rs#L1710) |
| `UI_BotSelectMenu_Init` | [`ui_bot_select_menu_init`](src/startserver.rs#L1728) |
| `UI_BotSelectMenu` | [`ui_bot_select_menu`](src/startserver.rs#L1865) |

### ui_team.c

| C | Rust |
|---|---|
| `TeamMain_MenuEvent` | [`team_main_menu_event`](src/team.rs#L26) |
| `TeamMain_MenuInit` | [`team_main_menu_init`](src/team.rs#L43) |
| `TeamMain_Cache` | [`team_main_cache`](src/team.rs#L95) |
| `UI_TeamMainMenu` | [`ui_team_main_menu`](src/team.rs#L101) |

### ui_video.c

| C | Rust |
|---|---|
| `DriverInfo_Event` | [`driver_info_event`](src/video.rs#L44) |
| `DriverInfo_MenuDraw` | [`driver_info_menu_draw`](src/video.rs#L56) |
| `DriverInfo_Cache` | [`driver_info_cache`](src/video.rs#L134) |
| `UI_DriverInfo_Menu` | [`ui_driver_info_menu`](src/video.rs#L171) |
| `GraphicsOptions_GetInitialVideo` | [`graphics_options_get_initial_video`](src/video.rs#L472) |
| `GraphicsOptions_CheckConfig` | [`graphics_options_check_config`](src/video.rs#L489) |
| `GraphicsOptions_UpdateMenuItems` | [`graphics_options_update_menu_items`](src/video.rs#L526) |
| `GraphicsOptions_ApplyChanges` | [`graphics_options_apply_changes`](src/video.rs#L570) |
| `GraphicsOptions_Event` | [`graphics_options_event`](src/video.rs#L645) |
| `GraphicsOptions_TQEvent` | [`graphics_options_tq_event`](src/video.rs#L720) |
| `GraphicsOptions_MenuDraw` | [`graphics_options_menu_draw`](src/video.rs#L731) |
| `GraphicsOptions_SetMenuItems` | [`graphics_options_set_menu_items`](src/video.rs#L739) |
| `GraphicsOptions_MenuInit` | [`graphics_options_menu_init`](src/video.rs#L817) |
| `GraphicsOptions_Cache` | [`graphics_options_cache`](src/video.rs#L1089) |
| `UI_GraphicsOptionsMenu` | [`ui_graphics_options_menu`](src/video.rs#L1100) |

### ui_addbots.c

| C | Rust |
|---|---|
| `UI_AddBotsMenu_FightEvent` | [`ui_add_bots_menu_fight_event`](src/addbots.rs#L82) |
| `UI_AddBotsMenu_BotEvent` | [`ui_add_bots_menu_bot_event`](src/addbots.rs#L101) |
| `UI_AddBotsMenu_BackEvent` | [`ui_add_bots_menu_back_event`](src/addbots.rs#L113) |
| `UI_AddBotsMenu_SetBotNames` | [`ui_add_bots_menu_set_bot_names`](src/addbots.rs#L122) |
| `UI_AddBotsMenu_UpEvent` | [`ui_add_bots_menu_up_event`](src/addbots.rs#L135) |
| `UI_AddBotsMenu_DownEvent` | [`ui_add_bots_menu_down_event`](src/addbots.rs#L148) |
| `UI_AddBotsMenu_SortCompare` | [`ui_add_bots_menu_sort_compare`](src/addbots.rs#L161) |
| `UI_AddBotsMenu_GetSortedBotNums` | [`ui_add_bots_menu_get_sorted_bot_nums`](src/addbots.rs#L172) |
| `UI_AddBotsMenu_Draw` | Удалена в ioq3. Баннер и фон — элементы меню в `ui_add_bots_menu_init`. |
| `UI_AddBotsMenu_Init` | [`ui_add_bots_menu_init`](src/addbots.rs#L189) |
| `UI_AddBots_Cache` | [`ui_add_bots_cache`](src/addbots.rs#L328) |
| `UI_AddBotsMenu` | [`ui_add_bots_menu`](src/addbots.rs#L336) |

### ui_removebots.c

| C | Rust |
|---|---|
| `UI_RemoveBotsMenu_SetBotNames` | [`ui_remove_bots_menu_set_bot_names`](src/removebots.rs#L72) |
| `UI_RemoveBotsMenu_DeleteEvent` | [`ui_remove_bots_menu_delete_event`](src/removebots.rs#L89) |
| `UI_RemoveBotsMenu_BotEvent` | [`ui_remove_bots_menu_bot_event`](src/removebots.rs#L101) |
| `UI_RemoveBotsMenu_BackEvent` | [`ui_remove_bots_menu_back_event`](src/removebots.rs#L113) |
| `UI_RemoveBotsMenu_UpEvent` | [`ui_remove_bots_menu_up_event`](src/removebots.rs#L121) |
| `UI_RemoveBotsMenu_DownEvent` | [`ui_remove_bots_menu_down_event`](src/removebots.rs#L134) |
| `UI_RemoveBotsMenu_GetBots` | [`ui_remove_bots_menu_get_bots`](src/removebots.rs#L147) |
| `UI_RemoveBots_Cache` | [`ui_remove_bots_cache`](src/removebots.rs#L171) |
| `UI_RemoveBotsMenu_Init` | [`ui_remove_bots_menu_init`](src/removebots.rs#L179) |
| `UI_RemoveBotsMenu` | [`ui_remove_bots_menu`](src/removebots.rs#L284) |

### ui_teamorders.c

| C | Rust |
|---|---|
| `UI_TeamOrdersMenu_BackEvent` | [`ui_team_orders_menu_back_event`](src/teamorders.rs#L68) |
| `UI_TeamOrdersMenu_SetList` | [`ui_team_orders_menu_set_list`](src/teamorders.rs#L76) |
| `UI_TeamOrdersMenu_Key` | [`ui_team_orders_menu_key`](src/teamorders.rs#L93) |
| `UI_TeamOrdersMenu_ListDraw` | [`ui_team_orders_menu_list_draw`](src/teamorders.rs#L146) |
| `UI_TeamOrdersMenu_ListEvent` | [`ui_team_orders_menu_list_event`](src/teamorders.rs#L173) |
| `UI_TeamOrdersMenu_BuildBotList` | [`ui_team_orders_menu_build_bot_list`](src/teamorders.rs#L208) |
| `UI_TeamOrdersMenu_Init` | [`ui_team_orders_menu_init`](src/teamorders.rs#L251) |
| `UI_TeamOrdersMenu_Cache` | [`ui_team_orders_menu_cache`](src/teamorders.rs#L308) |
| `UI_TeamOrdersMenu` | [`ui_team_orders_menu`](src/teamorders.rs#L316) |
| `UI_TeamOrdersMenu_f` | [`ui_team_orders_menu_f`](src/teamorders.rs#L323) |

### ui_loadconfig.c

| C | Rust |
|---|---|
| `LoadConfig_MenuEvent` | [`load_config_menu_event`](src/loadconfig.rs#L44) |
| `LoadConfig_MenuInit` | [`load_config_menu_init`](src/loadconfig.rs#L80) |
| `UI_LoadConfig_Cache` | [`ui_load_config_cache`](src/loadconfig.rs#L163) |
| `UI_LoadConfigMenu` | [`ui_load_config_menu`](src/loadconfig.rs#L181) |

### ui_saveconfig.c

| C | Rust |
|---|---|
| `UI_SaveConfigMenu_BackEvent` | [`ui_save_config_menu_back_event`](src/saveconfig.rs#L32) |
| `UI_SaveConfigMenu_SaveEvent` | [`ui_save_config_menu_save_event`](src/saveconfig.rs#L43) |
| `UI_SaveConfigMenu_SavenameDraw` | [`ui_save_config_menu_savename_draw`](src/saveconfig.rs#L60) |
| `UI_SaveConfigMenu_Init` | [`ui_save_config_menu_init`](src/saveconfig.rs#L84) |
| `UI_SaveConfigMenu_Cache` | [`ui_save_config_menu_cache`](src/saveconfig.rs#L136) |
| `UI_SaveConfigMenu` | [`ui_save_config_menu`](src/saveconfig.rs#L144) |

### ui_cdkey.c

| C | Rust |
|---|---|
| `UI_CDKeyMenu_Event` | [`ui_cd_key_menu_event`](src/cdkey.rs#L28) |
| `UI_CDKeyMenu_PreValidateKey` | [`ui_cd_key_menu_pre_validate_key`](src/cdkey.rs#L48) |
| `UI_CDKeyMenu_DrawKey` | [`ui_cd_key_menu_draw_key`](src/cdkey.rs#L58) |
| `UI_CDKeyMenu_Init` | [`ui_cd_key_menu_init`](src/cdkey.rs#L108) |
| `UI_CDKeyMenu_Cache` | [`ui_cd_key_menu_cache`](src/cdkey.rs#L162) |
| `UI_CDKeyMenu` | [`ui_cd_key_menu`](src/cdkey.rs#L170) |
| `UI_CDKeyMenu_f` | [`ui_cd_key_menu_f`](src/cdkey.rs#L176) |

### ui_mods.c

| C | Rust |
|---|---|
| `UI_Mods_MenuEvent` | [`ui_mods_menu_event`](src/mods.rs#L36) |
| `UI_Mods_ParseInfos` | [`ui_mods_parse_infos`](src/mods.rs#L56) |
| `UI_Mods_LoadMods` | [`ui_mods_load_mods`](src/mods.rs#L65) |
| `UI_Mods_MenuInit` | [`ui_mods_menu_init`](src/mods.rs#L87) |
| `UI_ModsMenu_Cache` | [`ui_mods_menu_cache`](src/mods.rs#L149) |
| `UI_ModsMenu` | [`ui_mods_menu`](src/mods.rs#L157) |
