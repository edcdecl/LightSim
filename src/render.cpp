#include "render.hpp"

#include <cstddef>

#include <filesystem>
#include <fstream>
#include <format>
#include <numbers>

#if 0
void dump(const std::vector<vec4>& values, const std::string& file_name) {
    {
        std::ofstream output(std::format("../{}", file_name), std::ios::trunc);
        for (size_t index = 0; index < values.size(); ++index)
            output << std::format("{} {},{},{}\n", index, values[index][0], values[index][1], values[index][2]);
        output.close();
    }
    __debugbreak();
}
#endif

void Renderer::Calculate() {
    if (frame < 300) {
        auto light_height = std::sin(static_cast<float>(frame * 45.83662439235437) * (std::numbers::pi_v<float> / 180.0f)) * 12;

#pragma omp parallel for default(none) shared(wave_height, sizes, light_height, light_position)
        for (std::size_t pixel_index = light_position - 1; pixel_index < light_position + sizes.light_length; ++pixel_index) {
            wave_height[pixel_index] = vec4_replicate(light_height);
        }
    }

#pragma omp parallel for default(none) shared(wave_height, wave_velocity, accumulated_light, sizes, ACCUMULATED_EXPOSURE)
    for (std::size_t pixel_index = 0; pixel_index < sizes.pixel_count; ++pixel_index) {
        const auto new_height = wave_height[pixel_index] + wave_velocity[pixel_index];
        wave_height[pixel_index] = new_height;
        accumulated_light[pixel_index] = vec4_abs(new_height) * ACCUMULATED_EXPOSURE + accumulated_light[pixel_index];
    }

    // only wave_velocity is written here, so neighboring heights can be read in place; out of range ones count as 0
#pragma omp parallel for default(none) shared(wave_height, wave_velocity, rgb_mass, sizes)
    for (std::size_t pixel_index = 0; pixel_index < sizes.pixel_count; ++pixel_index) {
        const auto left_height = pixel_index >= 1 ? wave_height[pixel_index - 1] : vec4 {};
        const auto right_height = pixel_index + 1 < sizes.pixel_count ? wave_height[pixel_index + 1] : vec4 {};
        const auto upper_height = pixel_index >= sizes.view_width ? wave_height[pixel_index - sizes.view_width] : vec4 {};
        const auto lower_height = pixel_index + sizes.view_width < sizes.pixel_count ? wave_height[pixel_index + sizes.view_width] : vec4 {};
        wave_velocity[pixel_index] += ((left_height + right_height + upper_height + lower_height) / 4.0f - wave_height[pixel_index]) * rgb_mass[pixel_index];
    }

    ++frame;
}

void Renderer::Render() {
#pragma omp parallel for default(none) shared(accumulated_light, sizes, pixel_mass, pixel_colors)
    for (size_t pixel_index = 0; pixel_index < sizes.pixel_count; ++pixel_index) {
        const auto exposure = vec4_min(accumulated_light[pixel_index], 1.0f);
        const auto base_color = exposure * exposure * 255.0f;
        const auto final_color = pixel_mass[pixel_index] < 1 ? vec4_min(base_color + GLASS_COLORS, 255.0f) : base_color;
        pixel_colors[pixel_index] = RGB(lroundl(final_color[0]), lroundl(final_color[1]), lroundl(final_color[2]));
    }

    auto bitmap_info = BITMAPINFO {
            .bmiHeader = {
                    .biSize = sizeof(BITMAPINFOHEADER),
                    .biWidth = sizes.view_width,
                    .biHeight = -sizes.view_width,
                    .biPlanes = 1,
                    .biBitCount = 32,
                    .biCompression = BI_RGB,
                    .biSizeImage = 0,
                    .biXPelsPerMeter = 0,
                    .biYPelsPerMeter = 0,
                    .biClrUsed = 0,
                    .biClrImportant = 0,
            }
    };

    render_dc_mutex.lock();

    if (!SetDIBitsToDevice(render_dc,
                           0, 0, sizes.view_width, sizes.view_width,
                           0, 0,
                           0, sizes.view_width,
                           pixel_colors.data(), &bitmap_info, DIB_RGB_COLORS))

        throw std::runtime_error("Failed to set DIBits");
    render_dc_mutex.unlock();

    {
        if (!std::filesystem::exists(std::format("./out/s{:02X}", sizes.scale)))
            std::filesystem::create_directory(std::format("./out/s{:02X}", sizes.scale));

        std::ofstream bitmap_file(std::format("./out/s{:02X}/t{:05}.bmp", sizes.scale, tick), std::ios::binary);

        BITMAPFILEHEADER bitmap_file_header = {
                .bfType = 0x4D42,
                .bfSize = static_cast<DWORD>(sizeof(BITMAPFILEHEADER) + sizeof(BITMAPINFOHEADER) + sizes.pixel_count * 4),
                .bfReserved1 = 0,
                .bfReserved2 = 0,
                .bfOffBits = sizeof(BITMAPFILEHEADER) + sizeof(BITMAPINFOHEADER),
        };

        bitmap_file.write(reinterpret_cast<const char*>(&bitmap_file_header), sizeof(BITMAPFILEHEADER));
        bitmap_file.write(reinterpret_cast<const char*>(&bitmap_info.bmiHeader), sizeof(BITMAPINFOHEADER));
        bitmap_file.write(reinterpret_cast<const char*>(pixel_colors.data()), sizes.pixel_count * 4);
        bitmap_file.close();
    }
}

DWORD WINAPI Renderer::Thread(LPVOID thread_parameter) {
    auto renderer = (Renderer*)thread_parameter;
    while (TRUE) {
        HANDLE event_handles[2] = {renderer->stop_render_event, renderer->next_render_event};
        if (WaitForMultipleObjects(2, event_handles, FALSE, INFINITE) == WAIT_OBJECT_0)
            break;
        ResetEvent(renderer->next_render_event);
        for (size_t step = 0; step < 16; ++step)
            renderer->Calculate();
        renderer->Render();
        ++renderer->tick;
        PostMessageW(renderer->window, WM_COPYRENDER, 0, 0);
    }
    return 0;
}
