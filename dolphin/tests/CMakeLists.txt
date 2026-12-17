find_package(Qt6 ${QT_MIN_VERSION} REQUIRED COMPONENTS Test)

# A private session bus on which nothing can be started on demand: the tests
# never reach the user's own bus, or a daemon installed there.
configure_file(session-bus.conf.in ${CMAKE_CURRENT_BINARY_DIR}/session-bus.conf @ONLY)
# The same, except that io.github.kartas39.K1Drive.Daemon can be started on demand -- by a
# program that fails at once, as a broken install would.
set(K1DRIVE_TEST_SERVICE_DIR ${CMAKE_CURRENT_BINARY_DIR}/activation)
configure_file(failing-daemon.service.in ${K1DRIVE_TEST_SERVICE_DIR}/io.github.kartas39.K1Drive.Daemon.service @ONLY)
configure_file(activating-bus.conf.in ${CMAKE_CURRENT_BINARY_DIR}/activating-bus.conf @ONLY)

# "Open in OneDrive" opens an address, and no test may start a browser: each
# test takes the https scheme itself (QDesktopServices::setUrlHandler), and
# should anything get past that, every program the desktop could start for an
# address is, first in PATH, a stand-in that only logs what it was given.
set(test_openers ${CMAKE_CURRENT_BINARY_DIR}/openers)
set(test_openers_log ${CMAKE_CURRENT_BINARY_DIR}/openers.log)
foreach(opener xdg-open kde-open kde-open5 kioclient kioclient5 firefox gio drkonqi)
    file(WRITE ${test_openers}/${opener} "#!/bin/sh\necho \"${opener} $*\" >> '${test_openers_log}'\n")
    file(CHMOD ${test_openers}/${opener} PERMISSIONS OWNER_READ OWNER_WRITE OWNER_EXECUTE)
endforeach()

set(test_home ${CMAKE_CURRENT_BINARY_DIR}/home)
# The last two make glibc fill every freed block with a pattern and skip its
# per-thread cache, so a read of freed memory crashes instead of seeing the
# old bytes by luck (an eviction once read a map key it had just erased, and
# passed under glibc's defaults).
set(test_environment
    QT_QPA_PLATFORM=offscreen
    BROWSER=true
    PATH=${test_openers}:$ENV{PATH}
    QT_PLUGIN_PATH=${CMAKE_BINARY_DIR}/bin
    LANGUAGE=en_US
    LC_ALL=C.UTF-8
    XDG_CONFIG_HOME=${test_home}/config
    XDG_DATA_HOME=${test_home}/data
    XDG_CACHE_HOME=${test_home}/cache
    XDG_STATE_HOME=${test_home}/state
    GLIBC_TUNABLES=glibc.malloc.tcache_count=0
    MALLOC_PERTURB_=165)

function(k1drive_dolphin_test name)
    add_executable(${name} ${name}.cpp testsupport.h)
    target_link_libraries(${name} PRIVATE k1drive_dolphin_core Qt6::Test Qt6::Widgets KF6::KIOWidgets KF6::KIOCore KF6::CoreAddons)
    target_compile_definitions(${name} PRIVATE
        K1DRIVE_OVERLAY_PLUGIN="$<TARGET_FILE:k1driveoverlay>"
        K1DRIVE_ACTIONS_PLUGIN="$<TARGET_FILE:k1driveactions>"
        K1DRIVE_PLUGIN_DIR="${CMAKE_BINARY_DIR}/bin")
    add_dependencies(${name} k1driveoverlay k1driveactions)
    add_test(NAME ${name} COMMAND dbus-run-session --config-file=${CMAKE_CURRENT_BINARY_DIR}/session-bus.conf -- $<TARGET_FILE:${name}>)
    set_tests_properties(${name} PROPERTIES ENVIRONMENT "${test_environment}" TIMEOUT 120)
endfunction()

k1drive_dolphin_test(overlayenginetest)
k1drive_dolphin_test(overlayplugintest)
k1drive_dolphin_test(actionplugintest)
k1drive_dolphin_test(noopentest)
# The plugin's words as they were before they were generated from the catalogue.
k1drive_dolphin_test(refusaltextstest)
target_compile_definitions(refusaltextstest PRIVATE K1DRIVE_EXPECTED_TEXTS="${CMAKE_CURRENT_SOURCE_DIR}/refusaltexts.expected")

# Two functions of actionplugintest need a bus of their own, or half a minute.
add_test(NAME actionplugintest_activation
         COMMAND dbus-run-session --config-file=${CMAKE_CURRENT_BINARY_DIR}/activating-bus.conf -- $<TARGET_FILE:actionplugintest> daemonFailsToStart)
set_tests_properties(actionplugintest_activation PROPERTIES ENVIRONMENT "${test_environment};K1DRIVE_TEST_ACTIVATING_BUS=1" TIMEOUT 60)
add_test(NAME actionplugintest_slow
         COMMAND dbus-run-session --config-file=${CMAKE_CURRENT_BINARY_DIR}/session-bus.conf -- $<TARGET_FILE:actionplugintest> keepingOnThisDeviceLongerThanTheDefaultTimeoutIsNotAFailure)
set_tests_properties(actionplugintest_slow PROPERTIES ENVIRONMENT "${test_environment};K1DRIVE_TEST_SLOW=1" TIMEOUT 120)
