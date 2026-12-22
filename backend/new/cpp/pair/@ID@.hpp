#pragma once

#include <string>

class @ID@ {
public:
    @ID@() = default;
    explicit @ID@(std::string name);

    [[nodiscard]] const std::string& name() const noexcept { return name_; }

private:
    std::string name_;
};
