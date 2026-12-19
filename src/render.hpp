#pragma once

#include "vec4.hpp"

#include <windows.h>
#include <span>
#include <mutex>
#include <cmath>
#include <omp_llvm.h>
#include <vector>

#define WM_COPYRENDER (WM_USER + 1)
#define WM_ERRORRENDER (WM_USER + 2)

#define DVWAVE_HEIGHT (0)
#define DVWAVE_VELOCITY (1)
#define DVACCUMULATED_LIGHT (2)
#define DVRGB_MASS (3)

#define COLOR_SHIFT (vec4 {0.06f, 0.0f, -0.06f, 0.0f})
#define GLASS_COLORS (vec4 {25.0f, 25.0f, 25.0f, 0.0f})

struct Renderer final {
    struct sizes_t {
        long scale;
        long view_width;
        long pixel_count;
        long light_length;
    } const sizes;

    constexpr static float ACCUMULATED_EXPOSURE = 0.0005;
    std::vector<vec4> wave_height;
    std::vector<vec4> wave_velocity;
    std::vector<vec4> accumulated_light;
    std::vector<vec4> rgb_mass;
    std::vector<float> pixel_mass;

    std::vector<COLORREF> pixel_colors;

    HANDLE stop_render_event;

    HANDLE render_thread;
    HWND window;
    long frame;
    long tick;
    long light_position;
    std::mutex render_dc_mutex;
    HDC render_dc;
    HBITMAP previous_render_bitmap;
    std::mutex error_mutex;
    std::wstring error;
    HANDLE next_render_event;

    explicit Renderer(HWND window, int initial_scale) : sizes(initial_scale,
                                                              initial_scale * 100,
                                                              (initial_scale * 100) * (initial_scale * 100),
                                                              lroundl(initial_scale * 100.0 / 6.0)),
                                                        wave_height(sizes.pixel_count),
                                                        wave_velocity(sizes.pixel_count),
                                                        accumulated_light(sizes.pixel_count),
                                                        rgb_mass(sizes.pixel_count),
                                                        pixel_mass(sizes.pixel_count),
                                                        pixel_colors(sizes.pixel_count),
                                                        window(window),
                                                        frame(0),
                                                        tick(0),
                                                        light_position(static_cast<long>(floor(sizes.view_width / 5.0) * sizes.view_width + floor(sizes.view_width / 5.0) + 1)) {
        omp_set_num_threads(omp_get_max_threads());
#pragma omp parallel for default(none) shared(pixel_mass, sizes, rgb_mass)
        for (size_t pixel_index = 0; pixel_index < sizes.pixel_count; ++pixel_index) {
            pixel_mass[pixel_index] = sqrt(pow(floor(pixel_index / sizes.view_width) - (sizes.view_width / 2.0), 2) +
                                           pow(((int)(pixel_index - 1) % sizes.view_width) - (sizes.view_width / 2.0), 2)) < sizes.view_width / 4.0 ? 0.75 : 1;
            // shift it ahead of time, so we don't have to waste time calculating in the render method
            rgb_mass[pixel_index] = pixel_mass[pixel_index] - COLOR_SHIFT;
        }

        next_render_event = CreateEventW(nullptr, TRUE, FALSE, nullptr);
        if (!next_render_event)
            throw std::runtime_error("Failed to create next render event\n");

        stop_render_event = CreateEventW(nullptr, TRUE, FALSE, nullptr);
        if (!stop_render_event)
            throw std::runtime_error("Failed to create stop render event\n");

        auto reference_dc = CreateDCW(L"DISPLAY", nullptr, nullptr, nullptr);
        if (!reference_dc)
            throw std::runtime_error("Failed to create reference DC\n");

        render_dc = CreateCompatibleDC(reference_dc);
        if (!render_dc)
            throw std::runtime_error("Failed to create render DC\n");

        auto render_bitmap = CreateCompatibleBitmap(reference_dc, sizes.view_width, sizes.view_width);
        if (!render_bitmap)
            throw std::runtime_error("Failed to create render bitmap\n");

        previous_render_bitmap = static_cast<HBITMAP>(SelectObject(render_dc, render_bitmap));
        if (!previous_render_bitmap)
            throw std::runtime_error("Failed to select render bitmap\n");

        if (!DeleteDC(reference_dc))
            throw std::runtime_error("Failed to delete reference DC\n");
    }

    ~Renderer() {
        SetEvent(stop_render_event);
        WaitForSingleObject(render_thread, INFINITE);
        CloseHandle(render_thread);
        CloseHandle(next_render_event);
        CloseHandle(stop_render_event);
        DeleteObject(SelectObject(render_dc, previous_render_bitmap));
        DeleteDC(render_dc);
    }

    void Calculate();
    void Render();
    static DWORD WINAPI Thread(LPVOID thread_parameter);
};
