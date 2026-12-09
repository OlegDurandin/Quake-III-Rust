[English](PORTING.md) · **Русский**

# Инвентаризация порта cgame из baseq3

Область исходников соответствует GPL cgame.q3asm при определённом Q3_VM и неопределённом MISSIONPACK. Приведённые ниже счётчики — это определения функций, о которых сообщает Clang. Кандидатом считается Rust-функция, найденная по нормализованному имени или по имени C-функции в её doc-комментарии. Совпадения имени недостаточно, чтобы установить эквивалентность поведения. Прочерк означает, что поиск не нашёл кандидата. Встроенные (inlined) реализации и переименованные функции требуют ручной проверки.

| Скомпонованный модуль | Функций C | Кандидатов до | Кандидатов после |
|---|---:|---:|---:|
| cg_consolecmds.c | 13 | 2 | 13 |
| cg_draw.c | 42 | 10 | 42 |
| cg_drawtools.c | 25 | 25 | 25 |
| cg_effects.c | 10 | 8 | 10 |
| cg_ents.c | 18 | 6 | 18 |
| cg_event.c | 7 | 5 | 7 |
| cg_info.c | 5 | 4 | 5 |
| cg_localents.c | 16 | 4 | 16 |
| cg_main.c | 23 | 19 | 19 |
| cg_marks.c | 28 | 6 | 28 |
| cg_players.c | 33 | 7 | 33 |
| cg_playerstate.c | 8 | 3 | 8 |
| cg_predict.c | 8 | 4 | 8 |
| cg_scoreboard.c | 5 | 2 | 5 |
| cg_servercmds.c | 22 | 4 | 12 |
| cg_snapshot.c | 7 | 1 | 7 |
| cg_view.c | 20 | 4 | 20 |
| cg_weapons.c | 32 | 18 | 31 |

Отдельные cg_particles.c и cg_newdraw.c не поставляют функций для baseq3 QVM. Реализация частиц, скомпилированная в cg_marks.c, учтена ниже. Нативный cg_syscalls.c в сборке QVM заменён на cg_syscalls.asm. Общие модули bg и qcommon находятся вне этого модуля.

## Проверка на retail-данных

Движок запускает обоих клиентов на одних и тех же retail-ассетах и записи протокола 68. Базовый уровень снят до правок q3-cgame. Каждый приведённый ниже снимок использует шесть номеров кадров timedemo из scripts/compare-cgame-demo.py, если не указано иное.

| four.dm_68 | До | После |
|---|---:|---:|
| Нативных аудиособытий | 3,050 | 3,051 |
| Точно совпавших кортежей событий (с учётом кратности) из 3,051 retail-событий | 2,131 | 3,051 |
| Упорядоченные сырые трассы событий совпадают побайтно | Нет | Да |
| Побитно совпавших стереопар PCM из 1,390,252 | 48,771 | 1,390,252 |
| Стерео-RMSE в знаковых 16-битных единицах сэмпла | 5,770.055 | 0 |

Кортежи событий включают время воспроизведения, тип события, сущность, канал и путь к сэмплу. Полные WAV-файлы из прогона «после» имеют SHA-256 `359ae933beda29ed80e68b4e14b5298dee75994d98360858c37a48a6c6a04038`. Контрольный прогон использует retail QVM второй раз.

| Кадр | Базовый SSIM | Итоговый SSIM | Изменённых пикселей в повторе retail вне lagometer |
|---:|---:|---:|---:|
| 40 | 0.995309 | 0.999675 | 0 |
| 160 | 0.995132 | 0.999996 | 0 |
| 320 | 0.988152 | 0.999993 | 0 |
| 640 | 0.973411 | 0.998599 | 0 |
| 960 | 0.996566 | 0.999921 | 0 |
| 1200 | 0.988115 | 0.999857 | 0 |

| Командная запись | Настройка оверлея | Кадр | Итоговый SSIM | Изменённых пикселей в повторе retail вне lagometer |
|---|---:|---:|---:|---:|
| q3dm6 TDM | 2 | 40 | 0.994785 | 0 |
| q3dm6 TDM | 2 | 160 | 1.000000 | 0 |
| q3dm6 TDM | 2 | 320 | 0.981690 | 0 |
| q3ctf2 CTF | 3 | 40 | 0.993770 | 0 |
| q3ctf2 CTF | 3 | 160 | 1.000000 | 0 |
| q3ctf2 CTF | 3 | 320 | 0.999997 | 0 |

Командные записи были сгенерированы team_demos_on_both_clients. Эти сравнения охватывают только текущую реализацию. Графические сравнения используют vm_ui 2. Тесты воспроизведения задействуют обе реализации cgame, позиции камеры и снапшоты. Сравнение FFA также захватывает аудиотрассу и микс.

## Дополнение: медиа оружия, предсказание и TDM

CG_RegisterWeapon теперь регистрирует модель, ствол, руки и запасной вариант, значки,
звуки, шейдеры, следы снарядов и callback-и гильз в ветках, специфичных для оружия.
CG_PredictPlayerState теперь обрабатывает сохраняемое окно команд,
обновления углов с фиксированным шагом, разрывы при телепортации и затухание накопленной
ошибки в соответствующих точках цикла повтора.

В сохранённой записи q3dm6 TDM промах молнии по стене несёт оружие ноль.
Ветка default в baseq3 CG_MissileHitWall проваливается в ветку
молнии. Игнорирование события отбрасывало его звук и след, а также пропускало оба
вызова генератора случайных чисел. Безголовая трассировка впервые обнаружила расхождение на серверном времени 12500 мс.
Последующие эффекты, включая взрыв BFG на кадре 320, использовали другие
случайные значения. CG_LightningBolt теперь также использует rand() % 360 для поворота
каждого попадания и высоту дульного среза при приседании из ioquake3.

| Кадр TDM, оверлей команд 2 | До | После | Изменённых пикселей в повторе retail |
|---:|---:|---:|---:|
| 40 | 0.994785 | 0.994495 | 0 |
| 160 | 1.000000 | 1.000000 | 0 |
| 320 | 0.981690 | 0.999994 | 0 |

Сравнение сохранённых снимков кадра 40 до и после изменения молнии локализует все 128 изменённых пикселей в lagometer (x=1239–1255, y=912–951 при 1280×960). Два нативных снимка совпадают побайтно вне графика. Исходные измерения включают его живую историю пинга. На four.dm_68 все 3,051 упорядоченных
звуковых события и все 1,390,252 стереопары по-прежнему точно совпадают с retail.

| Кадр four.dm_68 | Предыдущий SSIM | Текущий SSIM |
|---:|---:|---:|
| 40 | 0.999675 | 0.999966 |
| 160 | 0.999996 | 0.999996 |
| 320 | 0.999993 | 0.999993 |
| 640 | 0.998599 | 0.999999 |
| 960 | 0.999921 | 0.999921 |
| 1200 | 0.999857 | 0.999857 |

Повторный прогон QVM воспроизвёл каждый пиксель на всех шести кадрах.

## Известные различия и оставшаяся проверка

- Нативный движок напрямую вызывает девять типизированных методов CgameExport. Целочисленный диспетчер vmMain живёт на пути QVM. Нативная реализация использует CgameImport::print и CgameImport::error и форматирование Rust вместо C-varargs и обёрток линковки разделяемой библиотеки. Таблица по именам включает импорт error.
- Retail компилирует пять вспомогательных функций голосовых файлов/списков и пять функций воспроизведения/диспетчеризации голоса. Места вызова загрузки голосовых файлов в baseq3 неактивны, а retail-обёртки воспроизведения имеют тела только для MISSIONPACK. ioq3 прячет всю голосовую подсистему за MISSIONPACK. Нативный baseq3 принимает retail-команды vchat, vtchat и vtell как пустые операции.
- Вызов retail CG_SpawnRailTrail ограничен railgunFlash. Ни один retail-источник не устанавливает этот флаг до проверки. ioq3 удаляет функцию и сохраняет следы рейлгана, порождаемые событиями сущностей.
- cg_marks.c содержит реализацию частиц, используемую retail QVM. Нативный пул использует индексы. Непроизводимые виды частиц и путь C, который отправил бы неинициализированные вершины, опущены. Недопустимые лимиты частиц и индексы массивов имеют явные границы в Rust.
- Стереорендеринг по-прежнему использует retail-смещение глаз. 3D-прицел из ioq3 требует поддержки в рендерере для RF_CROSSHAIR, r_zProj и r_stereoSeparation. Это изменение рендерера находится вне этого крейта.
- Повторы не покрывают каждую конфигурацию HUD, запасные варианты моделей и скинов, комбинацию powerup-ов, вытеснение из пула следов, стереорежим или переход камеры. Регрессионный тест в marks.rs отдельно проверяет вытеснение следа из нескольких фрагментов. Таблицы отслеживают определения. Полная проверка эквивалентности ветка за веткой всех перечисленных функций остаётся открытой.

Нативная таблица cvar сохраняет все 89 retail-имён, значений по умолчанию и порядок регистрации. Три различия в флагах — это добавленные в ioq3 CVAR_SYSTEMINFO для g_synchronousClients, pmove_fixed и pmove_msec.

## Применённые исправления из ioq3

- consolecmds.rs — принимать клиента ноль и отправлять gc прямо серверу.
- draw.rs — выбирать командное голосование по индексу локального клиента.
- draw.rs — замерять FPS один раз на стереопару.
- ents.rs — вращать и пассажира, и вид вокруг начала координат движущегося браша.
- ents.rs — нормализовать упакованные RGB-каналы света перед отправкой.
- ents.rs — строить вращающийся базис мувера.
- ents.rs — транспонировать базис вращения мувера.
- ents.rs — вращать точку относительно начала координат мувера.
- localents.rs — проверять содержимое движущегося браша при удалении фрагментов в объёмах nodrop.
- main.rs — регистрировать управляемые сервером переменные движения с CVAR_SYSTEMINFO.
- main.rs — учитывать отключённый оверлей команды в userinfo.
- marks.rs — отклонять неактивный многоугольник до отсоединения.
- particles.rs — использовать целочисленные смещения для четырёх угловых трассировок.
- players.rs — разрешить дрейф рыскания торса в покое с TORSO_STAND2.
- players.rs — включать преобразованные сущности-браши в запросы содержимого.
- players.rs — выводить рыскание как значение с плавающей точкой.
- players.rs — сбрасывать сущности по переданному индексу клиента, даже при загрузке временной информации о клиенте.
- players.rs — закрывать файлы чрезмерного размера и завершать разбор заголовка на пустых токенах.
- playerstate.rs — пропускать отрицательные значения боеприпасов при вычислении малого боезапаса.
- playerstate.rs — использовать лидирующую команду TDM для предупреждений о фрагах и ограничить звуки флагов играми с целями.
- predict.rs — преобразовывать запрос содержимого по интерполированной позе браша.
- predict.rs — проверять тип предмета перед сравнением его тега флага.
- predict.rs — обновлять pmove_msec сразу после ограничения cvar.
- scoreboard.rs — восстанавливать белый цвет после заливки фона, чтобы счёт был виден.
- servercmds.rs — проверять счётчики оверлея и индексы клиентов.
- servercmds.rs — сбрасывать награды и флаг levelshot при рестарте.
- servercmds.rs — возвращаться после обработки remapShader.
- snapshot.rs — завершать диагностику о выходе за диапазон переводом строки.
- view.rs — оставлять наблюдателей в виде от первого лица при слежении за мёртвым игроком.
- view.rs — учитывать cg_blood при отрисовке повреждений на экране.
- view.rs — опускать неиспользуемые углы и смещение отдачи оружия.
- weapons.rs — проверять интерполированные водные браши на обоих концах траектории.
- weapons.rs — поддерживать оружие вида слева и по центру, окрашивать рейлган цветом клиента, выбирать стреляющую сущность для игроков на подиуме и ограничивать вспышки временем дульного среза.
- weapons.rs — сохранять время выстрела рейлгана для настроенного цвета рейла.
- weapons.rs — учитывать содержимое браша при решении, нужно ли выпускать дым.
- weapons.rs — запрашивать интерполированное содержимое браша на обоих концах трассы дробинки.
- weapons.rs — учитывать содержимое браша при трассировке границ воды.

## cg_consolecmds.c

| Функция C | Кандидат до | Кандидат после |
|---|---|---|
| `CG_TargetCommand_f` | — | `consolecmds::target_command_f` |
| `CG_SizeUp_f` | — | `consolecmds::size_up_f` |
| `CG_SizeDown_f` | — | `consolecmds::size_down_f` |
| `CG_Viewpos_f` | — | `consolecmds::viewpos_f` |
| `CG_ScoresDown_f` | — | `consolecmds::scores_down_f` |
| `CG_ScoresUp_f` | — | `consolecmds::scores_up_f` |
| `CG_TellTarget_f` | — | `consolecmds::tell_target_f` |
| `CG_TellAttacker_f` | — | `consolecmds::tell_attacker_f` |
| `CG_VoiceTellTarget_f` | — | `consolecmds::voice_tell_target_f` |
| `CG_VoiceTellAttacker_f` | — | `consolecmds::voice_tell_attacker_f` |
| `CG_StartOrbit_f` | — | `consolecmds::start_orbit_f` |
| `CG_ConsoleCommand` | `lib::console_command`, `consolecmds::cg_console_command`, `main::console_command` | `lib::console_command`, `consolecmds::cg_console_command`, `main::console_command` |
| `CG_InitConsoleCommands` | `consolecmds::init_console_commands` | `consolecmds::init_console_commands` |

## cg_draw.c

| Функция C | Кандидат до | Кандидат после |
|---|---|---|
| `CG_DrawField` | — | `draw::draw_field` |
| `CG_Draw3DModel` | `draw::draw_3d_model` | `draw::draw_3d_model` |
| `CG_DrawHead` | `draw::draw_head` | `draw::draw_head` |
| `CG_DrawFlagModel` | `draw::draw_flag_model` | `draw::draw_flag_model` |
| `CG_DrawStatusBarHead` | — | `draw::draw_status_bar_head` |
| `CG_DrawStatusBarFlag` | — | `draw::draw_status_bar_flag` |
| `CG_DrawTeamBackground` | `draw::draw_team_background` | `draw::draw_team_background` |
| `CG_DrawStatusBar` | — | `draw::draw_status_bar` |
| `CG_DrawAttacker` | — | `draw::draw_attacker` |
| `CG_DrawSnapshot` | — | `draw::draw_snapshot` |
| `CG_DrawFPS` | — | `draw::draw_fps` |
| `CG_DrawTimer` | — | `draw::draw_timer` |
| `CG_DrawTeamOverlay` | `draw::draw_team_overlay` | `draw::draw_team_overlay` |
| `CG_DrawUpperRight` | — | `draw::draw_upper_right` |
| `CG_DrawScores` | — | `draw::draw_scores` |
| `CG_DrawPowerups` | `draw::draw_powerups` | `draw::draw_powerups` |
| `CG_DrawLowerRight` | — | `draw::draw_lower_right` |
| `CG_DrawPickupItem` | — | `draw::draw_pickup_item` |
| `CG_DrawLowerLeft` | — | `draw::draw_lower_left` |
| `CG_DrawTeamInfo` | — | `draw::draw_team_info` |
| `CG_DrawHoldableItem` | — | `draw::draw_holdable_item` |
| `CG_DrawReward` | — | `draw::draw_reward` |
| `CG_AddLagometerFrameInfo` | `draw::add_lagometer_frame_info` | `draw::add_lagometer_frame_info` |
| `CG_AddLagometerSnapshotInfo` | `draw::add_lagometer_snapshot_info` | `draw::add_lagometer_snapshot_info` |
| `CG_DrawDisconnect` | — | `draw::draw_disconnect` |
| `CG_DrawLagometer` | — | `draw::draw_lagometer` |
| `CG_CenterPrint` | `draw::center_print` | `draw::center_print` |
| `CG_DrawCenterString` | — | `draw::draw_center_string` |
| `CG_DrawCrosshair` | — | `draw::draw_crosshair` |
| `CG_ScanForCrosshairEntity` | — | `draw::scan_for_crosshair_entity` |
| `CG_DrawCrosshairNames` | — | `draw::draw_crosshair_names` |
| `CG_DrawSpectator` | — | `draw::draw_spectator` |
| `CG_DrawVote` | — | `draw::draw_vote` |
| `CG_DrawTeamVote` | — | `draw::draw_team_vote` |
| `CG_DrawScoreboard` | — | `draw::draw_scoreboard` |
| `CG_DrawIntermission` | — | `draw::draw_intermission` |
| `CG_DrawFollow` | — | `draw::draw_follow` |
| `CG_DrawAmmoWarning` | — | `draw::draw_ammo_warning` |
| `CG_DrawWarmup` | — | `draw::draw_warmup` |
| `CG_Draw2D` | — | `draw::draw_2d` |
| `CG_DrawTourneyScoreboard` | — | `draw::draw_tourney_scoreboard` |
| `CG_DrawActive` | `draw::draw_active` | `draw::draw_active` |

## cg_drawtools.c

| Функция C | Кандидат до | Кандидат после |
|---|---|---|
| `CG_AdjustFrom640` | `drawtools::adjust_from_640` | `drawtools::adjust_from_640` |
| `CG_FillRect` | `drawtools::fill_rect` | `drawtools::fill_rect` |
| `CG_DrawSides` | `drawtools::draw_sides` | `drawtools::draw_sides` |
| `CG_DrawTopBottom` | `drawtools::draw_top_bottom` | `drawtools::draw_top_bottom` |
| `CG_DrawRect` | `drawtools::draw_rect` | `drawtools::draw_rect` |
| `CG_DrawPic` | `drawtools::draw_pic` | `drawtools::draw_pic` |
| `CG_DrawChar` | `drawtools::draw_char` | `drawtools::draw_char` |
| `CG_DrawStringExt` | `drawtools::draw_string_ext` | `drawtools::draw_string_ext` |
| `CG_DrawBigString` | `drawtools::draw_big_string` | `drawtools::draw_big_string` |
| `CG_DrawBigStringColor` | `drawtools::draw_big_string_color` | `drawtools::draw_big_string_color` |
| `CG_DrawSmallString` | `drawtools::draw_small_string` | `drawtools::draw_small_string` |
| `CG_DrawSmallStringColor` | `drawtools::draw_small_string_color` | `drawtools::draw_small_string_color` |
| `CG_DrawStrlen` | `drawtools::draw_strlen` | `drawtools::draw_strlen` |
| `CG_TileClearBox` | `drawtools::tile_clear_box` | `drawtools::tile_clear_box` |
| `CG_TileClear` | `drawtools::tile_clear` | `drawtools::tile_clear` |
| `CG_FadeColor` | `drawtools::fade_color` | `drawtools::fade_color` |
| `CG_TeamColor` | `drawtools::team_color` | `drawtools::team_color` |
| `CG_GetColorForHealth` | `drawtools::get_color_for_health` | `drawtools::get_color_for_health` |
| `CG_ColorForHealth` | `drawtools::color_for_health` | `drawtools::color_for_health` |
| `UI_DrawBannerString2` | `drawtools::ui_draw_banner_string2` | `drawtools::ui_draw_banner_string2` |
| `UI_DrawBannerString` | `drawtools::ui_draw_banner_string` | `drawtools::ui_draw_banner_string` |
| `UI_ProportionalStringWidth` | `drawtools::ui_proportional_string_width` | `drawtools::ui_proportional_string_width` |
| `UI_DrawProportionalString2` | `drawtools::ui_draw_proportional_string2` | `drawtools::ui_draw_proportional_string2` |
| `UI_ProportionalSizeScale` | `drawtools::ui_proportional_size_scale` | `drawtools::ui_proportional_size_scale` |
| `UI_DrawProportionalString` | `drawtools::ui_draw_proportional_string` | `drawtools::ui_draw_proportional_string` |

## cg_effects.c

| Функция C | Кандидат до | Кандидат после |
|---|---|---|
| `CG_BubbleTrail` | `effects::bubble_trail` | `effects::bubble_trail` |
| `CG_SmokePuff` | `effects::smoke_puff` | `effects::smoke_puff` |
| `CG_SpawnEffect` | `effects::spawn_effect` | `effects::spawn_effect` |
| `CG_ScorePlum` | `effects::score_plum` | `effects::score_plum` |
| `CG_MakeExplosion` | `effects::make_explosion` | `effects::make_explosion` |
| `CG_Bleed` | `effects::bleed` | `effects::bleed` |
| `CG_LaunchGib` | — | `effects::launch_gib` |
| `CG_GibPlayer` | `effects::gib_player` | `effects::gib_player` |
| `CG_LaunchExplode` | — | `effects::launch_explode` |
| `CG_BigExplode` | `effects::big_explode` | `effects::big_explode` |

## cg_ents.c

| Функция C | Кандидат до | Кандидат после |
|---|---|---|
| `CG_PositionEntityOnTag` | `ents::position_entity_on_tag` | `ents::position_entity_on_tag` |
| `CG_PositionRotatedEntityOnTag` | `ents::position_rotated_entity_on_tag` | `ents::position_rotated_entity_on_tag` |
| `CG_SetEntitySoundPosition` | `ents::set_entity_sound_position` | `ents::set_entity_sound_position` |
| `CG_EntityEffects` | — | `ents::entity_effects` |
| `CG_General` | — | `ents::general` |
| `CG_Speaker` | — | `ents::speaker` |
| `CG_Item` | — | `ents::item` |
| `CG_Missile` | — | `ents::missile` |
| `CG_Grapple` | — | `ents::grapple` |
| `CG_Mover` | — | `ents::mover` |
| `CG_Beam` | `ents::beam` | `ents::beam` |
| `CG_Portal` | — | `ents::portal` |
| `CG_AdjustPositionForMover` | `ents::adjust_position_for_mover` | `ents::adjust_position_for_mover` |
| `CG_InterpolateEntityPosition` | — | `ents::interpolate_entity_position` |
| `CG_CalcEntityLerpPositions` | — | `ents::calc_entity_lerp_positions` |
| `CG_TeamBase` | — | `ents::team_base` |
| `CG_AddCEntity` | — | `ents::add_c_entity` |
| `CG_AddPacketEntities` | `ents::add_packet_entities` | `ents::add_packet_entities` |

## cg_event.c

| Функция C | Кандидат до | Кандидат после |
|---|---|---|
| `CG_PlaceString` | `event::place_string` | `event::place_string` |
| `CG_Obituary` | `event::obituary` | `event::obituary` |
| `CG_UseItem` | — | `event::use_item` |
| `CG_ItemPickup` | — | `event::item_pickup` |
| `CG_PainEvent` | `event::pain_event` | `event::pain_event` |
| `CG_EntityEvent` | `event::entity_event` | `event::entity_event` |
| `CG_CheckEvents` | `event::check_events` | `event::check_events` |

## cg_info.c

| Функция C | Кандидат до | Кандидат после |
|---|---|---|
| `CG_DrawLoadingIcons` | — | `info::draw_loading_icons` |
| `CG_LoadingString` | `info::loading_string` | `info::loading_string` |
| `CG_LoadingItem` | `info::loading_item` | `info::loading_item` |
| `CG_LoadingClient` | `info::loading_client` | `info::loading_client` |
| `CG_DrawInformation` | `info::draw_information` | `info::draw_information` |

## cg_localents.c

| Функция C | Кандидат до | Кандидат после |
|---|---|---|
| `CG_InitLocalEntities` | `localents::init_local_entities` | `localents::init_local_entities` |
| `CG_FreeLocalEntity` | `localents::free_local_entity` | `localents::free_local_entity` |
| `CG_AllocLocalEntity` | `localents::alloc_local_entity` | `localents::alloc_local_entity` |
| `CG_BloodTrail` | — | `localents::blood_trail` |
| `CG_FragmentBounceMark` | — | `localents::fragment_bounce_mark` |
| `CG_FragmentBounceSound` | — | `localents::fragment_bounce_sound` |
| `CG_ReflectVelocity` | — | `localents::reflect_velocity` |
| `CG_AddFragment` | — | `localents::add_fragment` |
| `CG_AddFadeRGB` | — | `localents::add_fade_rgb` |
| `CG_AddMoveScaleFade` | — | `localents::add_move_scale_fade` |
| `CG_AddScaleFade` | — | `localents::add_scale_fade` |
| `CG_AddFallScaleFade` | — | `localents::add_fall_scale_fade` |
| `CG_AddExplosion` | — | `localents::add_explosion` |
| `CG_AddSpriteExplosion` | — | `localents::add_sprite_explosion` |
| `CG_AddScorePlum` | — | `localents::add_score_plum` |
| `CG_AddLocalEntities` | `localents::add_local_entities` | `localents::add_local_entities` |

## cg_main.c

| Функция C | Кандидат до | Кандидат после |
|---|---|---|
| `vmMain` | — | — |
| `CG_RegisterCvars` | `main::register_cvars` | `main::register_cvars` |
| `CG_ForceModelChange` | `main::force_model_change` | `main::force_model_change` |
| `CG_UpdateCvars` | `main::update_cvars` | `main::update_cvars` |
| `CG_CrosshairPlayer` | `lib::crosshair_player`, `main::crosshair_player_num`, `main::crosshair_player` | `lib::crosshair_player`, `main::crosshair_player_num`, `main::crosshair_player` |
| `CG_LastAttacker` | `lib::last_attacker`, `main::last_attacker_num`, `main::last_attacker` | `lib::last_attacker`, `main::last_attacker_num`, `main::last_attacker` |
| `CG_Printf` | — | — |
| `CG_Error` | `lib::error` | `lib::error` |
| `Com_Error` | — | — |
| `Com_Printf` | — | — |
| `CG_Argv` | `lib::argv` | `lib::argv` |
| `CG_RegisterItemSounds` | `main::register_item_sounds` | `main::register_item_sounds` |
| `CG_RegisterSounds` | `main::register_sounds` | `main::register_sounds` |
| `CG_RegisterGraphics` | `main::register_graphics` | `main::register_graphics` |
| `CG_BuildSpectatorString` | `main::build_spectator_string` | `main::build_spectator_string` |
| `CG_RegisterClients` | `main::register_clients` | `main::register_clients` |
| `CG_ConfigString` | `local::config_string` | `local::config_string` |
| `CG_StartMusic` | `main::start_music` | `main::start_music` |
| `CG_Init` | `lib::init`, `main::cg_init`, `main::init` | `lib::init`, `main::cg_init`, `main::init` |
| `CG_Shutdown` | `lib::shutdown`, `main::shutdown` | `lib::shutdown`, `main::shutdown` |
| `CG_EventHandling` | `lib::event_handling`, `main::event_handling` | `lib::event_handling`, `main::event_handling` |
| `CG_KeyEvent` | `lib::key_event`, `main::key_event` | `lib::key_event`, `main::key_event` |
| `CG_MouseEvent` | `lib::mouse_event`, `main::mouse_event` | `lib::mouse_event`, `main::mouse_event` |

## cg_marks.c

| Функция C | Кандидат до | Кандидат после |
|---|---|---|
| `CG_InitMarkPolys` | `marks::init_mark_polys` | `marks::init_mark_polys` |
| `CG_FreeMarkPoly` | — | `marks::free_mark_poly` |
| `CG_AllocMark` | — | `marks::alloc_mark` |
| `CG_ImpactMark` | `marks::impact_mark` | `marks::impact_mark` |
| `CG_AddMarks` | `marks::add_marks` | `marks::add_marks` |
| `CG_ClearParticles` | `particles::clear_particles` | `particles::clear_particles` |
| `CG_AddParticleToScene` | — | `particles::add_particle_to_scene` |
| `CG_AddParticles` | `particles::add_particles` | `particles::add_particles` |
| `CG_ParticleSnowFlurry` | — | `particles::particle_snow_flurry` |
| `CG_ParticleSnow` | — | `particles::particle_snow` |
| `CG_ParticleBubble` | — | `particles::particle_bubble` |
| `CG_ParticleSmoke` | — | `particles::particle_smoke` |
| `CG_ParticleBulletDebris` | — | `particles::particle_bullet_debris` |
| `CG_ParticleExplosion` | `particles::particle_explosion` | `particles::particle_explosion` |
| `CG_AddParticleShrapnel` | — | `particles::add_particle_shrapnel` |
| `CG_NewParticleArea` | — | `particles::new_particle_area` |
| `CG_SnowLink` | — | `particles::snow_link` |
| `CG_ParticleImpactSmokePuff` | — | `particles::particle_impact_smoke_puff` |
| `CG_Particle_Bleed` | — | `particles::particle_bleed` |
| `CG_Particle_OilParticle` | — | `particles::particle_oil_particle` |
| `CG_Particle_OilSlick` | — | `particles::particle_oil_slick` |
| `CG_OilSlickRemove` | — | `particles::oil_slick_remove` |
| `ValidBloodPool` | — | `particles::valid_blood_pool` |
| `CG_BloodPool` | — | `particles::blood_pool` |
| `CG_ParticleBloodCloud` | — | `particles::particle_blood_cloud` |
| `CG_ParticleSparks` | — | `particles::particle_sparks` |
| `CG_ParticleDust` | — | `particles::particle_dust` |
| `CG_ParticleMisc` | — | `particles::particle_misc` |

## cg_players.c

| Функция C | Кандидат до | Кандидат после |
|---|---|---|
| `CG_CustomSound` | `players::custom_sound` | `players::custom_sound` |
| `CG_ParseAnimationFile` | — | `players::parse_animation_file` |
| `CG_FileExists` | — | `players::file_exists` |
| `CG_FindClientModelFile` | — | `players::find_client_model_file` |
| `CG_FindClientHeadFile` | — | `players::find_client_head_file` |
| `CG_RegisterClientSkin` | — | `players::register_client_skin` |
| `CG_RegisterClientModelname` | — | `players::register_client_modelname` |
| `CG_ColorFromString` | — | `players::color_from_string` |
| `CG_LoadClientInfo` | — | `players::load_client_info` |
| `CG_CopyClientInfoModel` | — | `players::copy_client_info_model` |
| `CG_ScanForExistingClientInfo` | — | `players::scan_for_existing_client_info` |
| `CG_SetDeferredClientInfo` | — | `players::set_deferred_client_info` |
| `CG_NewClientInfo` | `players::new_client_info` | `players::new_client_info` |
| `CG_LoadDeferredPlayers` | `players::load_deferred_players` | `players::load_deferred_players` |
| `CG_SetLerpFrameAnimation` | — | `players::set_lerp_frame_animation` |
| `CG_RunLerpFrame` | — | `players::run_lerp_frame` |
| `CG_ClearLerpFrame` | — | `players::clear_lerp_frame` |
| `CG_PlayerAnimation` | — | `players::player_animation` |
| `CG_SwingAngles` | — | `players::swing_angles` |
| `CG_AddPainTwitch` | — | `players::add_pain_twitch` |
| `CG_PlayerAngles` | — | `players::player_angles` |
| `CG_HasteTrail` | — | `players::haste_trail` |
| `CG_TrailItem` | — | `players::trail_item` |
| `CG_PlayerFlag` | — | `players::player_flag` |
| `CG_PlayerPowerups` | — | `players::player_powerups` |
| `CG_PlayerFloatSprite` | — | `players::player_float_sprite` |
| `CG_PlayerSprites` | — | `players::player_sprites` |
| `CG_PlayerShadow` | — | `players::player_shadow` |
| `CG_PlayerSplash` | `players::player_splash` | `players::player_splash` |
| `CG_AddRefEntityWithPowerups` | `players::add_ref_entity_with_powerups` | `players::add_ref_entity_with_powerups` |
| `CG_LightVerts` | — | `players::light_verts` |
| `CG_Player` | `players::player` | `players::player` |
| `CG_ResetPlayerEntity` | `players::reset_player_entity` | `players::reset_player_entity` |

## cg_playerstate.c

| Функция C | Кандидат до | Кандидат после |
|---|---|---|
| `CG_CheckAmmo` | — | `playerstate::check_ammo` |
| `CG_DamageFeedback` | — | `playerstate::damage_feedback` |
| `CG_Respawn` | `playerstate::respawn` | `playerstate::respawn` |
| `CG_CheckPlayerstateEvents` | — | `playerstate::check_playerstate_events` |
| `CG_CheckChangedPredictableEvents` | `playerstate::check_changed_predictable_events` | `playerstate::check_changed_predictable_events` |
| `pushReward` | — | `playerstate::push_reward` |
| `CG_CheckLocalSounds` | — | `playerstate::check_local_sounds` |
| `CG_TransitionPlayerState` | `playerstate::transition_player_state` | `playerstate::transition_player_state` |

## cg_predict.c

| Функция C | Кандидат до | Кандидат после |
|---|---|---|
| `CG_BuildSolidList` | `predict::build_solid_list` | `predict::build_solid_list` |
| `CG_ClipMoveToEntities` | — | `predict::clip_move_to_entities` |
| `CG_Trace` | `predict::trace` | `predict::trace` |
| `CG_PointContents` | `predict::point_contents` | `predict::point_contents` |
| `CG_InterpolatePlayerState` | — | `predict::interpolate_player_state` |
| `CG_TouchItem` | — | `predict::touch_item` |
| `CG_TouchTriggerPrediction` | — | `predict::touch_trigger_prediction` |
| `CG_PredictPlayerState` | `predict::predict_player_state` | `predict::predict_player_state` |

## cg_scoreboard.c

| Функция C | Кандидат до | Кандидат после |
|---|---|---|
| `CG_DrawClientScore` | — | `scoreboard::draw_client_score` |
| `CG_TeamScoreboard` | — | `scoreboard::team_scoreboard` |
| `CG_DrawOldScoreboard` | `scoreboard::draw_old_scoreboard` | `scoreboard::draw_old_scoreboard` |
| `CG_CenterGiantLine` | — | `scoreboard::center_giant_line` |
| `CG_DrawOldTourneyScoreboard` | `scoreboard::draw_old_tourney_scoreboard` | `scoreboard::draw_old_tourney_scoreboard` |

## cg_servercmds.c

| Функция C | Кандидат до | Кандидат после |
|---|---|---|
| `CG_ParseScores` | — | `servercmds::parse_scores` |
| `CG_ParseTeamInfo` | — | `servercmds::parse_team_info` |
| `CG_ParseServerinfo` | `servercmds::parse_serverinfo` | `servercmds::parse_serverinfo` |
| `CG_ParseWarmup` | — | `servercmds::parse_warmup` |
| `CG_SetConfigValues` | `servercmds::set_config_values` | `servercmds::set_config_values` |
| `CG_ShaderStateChanged` | `servercmds::shader_state_changed` | `servercmds::shader_state_changed` |
| `CG_ConfigStringModified` | — | `servercmds::config_string_modified` |
| `CG_AddToTeamChat` | — | `servercmds::add_to_team_chat` |
| `CG_MapRestart` | — | `servercmds::map_restart` |
| `CG_ParseVoiceChats` | — | — |
| `CG_LoadVoiceChats` | — | — |
| `CG_HeadModelVoiceChats` | — | — |
| `CG_GetVoiceChat` | — | — |
| `CG_VoiceChatListForClient` | — | — |
| `CG_PlayVoiceChat` | — | — |
| `CG_PlayBufferedVoiceChats` | — | — |
| `CG_AddBufferedVoiceChat` | — | — |
| `CG_VoiceChatLocal` | — | — |
| `CG_VoiceChat` | — | — |
| `CG_RemoveChatEscapeChar` | — | `servercmds::remove_chat_escape_char` |
| `CG_ServerCommand` | — | `servercmds::server_command` |
| `CG_ExecuteNewServerCommands` | `servercmds::execute_new_server_commands` | `servercmds::execute_new_server_commands` |

## cg_snapshot.c

| Функция C | Кандидат до | Кандидат после |
|---|---|---|
| `CG_ResetEntity` | — | `snapshot::reset_entity` |
| `CG_TransitionEntity` | — | `snapshot::transition_entity` |
| `CG_SetInitialSnapshot` | — | `snapshot::set_initial_snapshot` |
| `CG_TransitionSnapshot` | — | `snapshot::transition_snapshot` |
| `CG_SetNextSnap` | — | `snapshot::set_next_snap` |
| `CG_ReadNextSnapshot` | — | `snapshot::read_next_snapshot` |
| `CG_ProcessSnapshots` | `snapshot::process_snapshots` | `snapshot::process_snapshots` |

## cg_view.c

| Функция C | Кандидат до | Кандидат после |
|---|---|---|
| `CG_TestModel_f` | — | `view::test_model_f` |
| `CG_TestGun_f` | — | `view::test_gun_f` |
| `CG_TestModelNextFrame_f` | — | `view::test_model_next_frame_f` |
| `CG_TestModelPrevFrame_f` | — | `view::test_model_prev_frame_f` |
| `CG_TestModelNextSkin_f` | — | `view::test_model_next_skin_f` |
| `CG_TestModelPrevSkin_f` | — | `view::test_model_prev_skin_f` |
| `CG_AddTestModel` | — | `view::add_test_model` |
| `CG_CalcVrect` | — | `view::calc_vrect` |
| `CG_OffsetThirdPersonView` | — | `view::offset_third_person_view` |
| `CG_StepOffset` | — | `view::step_offset` |
| `CG_OffsetFirstPersonView` | — | `view::offset_first_person_view` |
| `CG_ZoomDown_f` | `view::zoom_down_f` | `view::zoom_down_f` |
| `CG_ZoomUp_f` | `view::zoom_up_f` | `view::zoom_up_f` |
| `CG_CalcFov` | — | `view::calc_fov` |
| `CG_DamageBlendBlob` | — | `view::damage_blend_blob` |
| `CG_CalcViewValues` | — | `view::calc_view_values` |
| `CG_PowerupTimerSounds` | — | `view::powerup_timer_sounds` |
| `CG_AddBufferedSound` | `view::add_buffered_sound` | `view::add_buffered_sound` |
| `CG_PlayBufferedSounds` | — | `view::play_buffered_sounds` |
| `CG_DrawActiveFrame` | `lib::draw_active_frame`, `main::draw_active_frame`, `view::cg_draw_active_frame` | `lib::draw_active_frame`, `main::draw_active_frame`, `view::cg_draw_active_frame` |

## cg_weapons.c

| Функция C | Кандидат до | Кандидат после |
|---|---|---|
| `CG_MachineGunEjectBrass` | — | `weapons::machinegun_eject_brass` |
| `CG_ShotgunEjectBrass` | — | `weapons::shotgun_eject_brass` |
| `CG_RailTrail` | `weapons::rail_trail` | `weapons::rail_trail` |
| `CG_RocketTrail` | — | `weapons::rocket_trail` |
| `CG_PlasmaTrail` | — | `weapons::plasma_trail` |
| `CG_GrappleTrail` | `weapons::grapple_trail` | `weapons::grapple_trail` |
| `CG_GrenadeTrail` | — | `weapons::grenade_trail` |
| `CG_RegisterWeapon` | `weapons::register_weapon` | `weapons::register_weapon` |
| `CG_RegisterItemVisuals` | `weapons::register_item_visuals` | `weapons::register_item_visuals` |
| `CG_MapTorsoToWeaponFrame` | — | `weapons::map_torso_to_weapon_frame` |
| `CG_CalculateWeaponPosition` | — | `weapons::calculate_weapon_position` |
| `CG_LightningBolt` | `weapons::lightning_bolt` | `weapons::lightning_bolt` |
| `CG_SpawnRailTrail` | — | — |
| `CG_MachinegunSpinAngle` | — | `weapons::machinegun_spin_angle` |
| `CG_AddWeaponWithPowerups` | `weapons::add_weapon_with_powerups` | `weapons::add_weapon_with_powerups` |
| `CG_AddPlayerWeapon` | `weapons::add_player_weapon` | `weapons::add_player_weapon` |
| `CG_AddViewWeapon` | `weapons::add_view_weapon` | `weapons::add_view_weapon` |
| `CG_DrawWeaponSelect` | `weapons::draw_weapon_select` | `weapons::draw_weapon_select` |
| `CG_WeaponSelectable` | — | `weapons::weapon_selectable` |
| `CG_NextWeapon_f` | `weapons::next_weapon_f` | `weapons::next_weapon_f` |
| `CG_PrevWeapon_f` | `weapons::prev_weapon_f` | `weapons::prev_weapon_f` |
| `CG_Weapon_f` | `weapons::weapon_f` | `weapons::weapon_f` |
| `CG_OutOfAmmoChange` | `weapons::out_of_ammo_change` | `weapons::out_of_ammo_change` |
| `CG_FireWeapon` | `weapons::fire_weapon` | `weapons::fire_weapon` |
| `CG_MissileHitWall` | `weapons::missile_hit_wall` | `weapons::missile_hit_wall` |
| `CG_MissileHitPlayer` | `weapons::missile_hit_player` | `weapons::missile_hit_player` |
| `CG_ShotgunPellet` | — | `weapons::shotgun_pellet` |
| `CG_ShotgunPattern` | — | `weapons::shotgun_pattern` |
| `CG_ShotgunFire` | `weapons::shotgun_fire` | `weapons::shotgun_fire` |
| `CG_Tracer` | — | `weapons::tracer` |
| `CG_CalcMuzzlePoint` | — | `weapons::calc_muzzle_point` |
| `CG_Bullet` | `weapons::bullet` | `weapons::bullet` |
