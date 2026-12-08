from __future__ import annotations

from collections.abc import Mapping
from typing import Any, TypeVar, BinaryIO, TextIO, TYPE_CHECKING, Generator

from attrs import define as _attrs_define
from attrs import field as _attrs_field

from ..types import UNSET, Unset

from ..types import UNSET, Unset
from typing import cast






T = TypeVar("T", bound="AuthorizationCodeRequest")



@_attrs_define
class AuthorizationCodeRequest:
    """ An authorization code, written whole but for `code`, which a `PUT`
    keeps when it is left out. The digits are taken and never shown.

        Attributes:
            name (str):
            code (None | str | Unset): The digits (1–16), unique in the tenant. Required to create.
            enabled (bool | Unset):
     """

    name: str
    code: None | str | Unset = UNSET
    enabled: bool | Unset = UNSET





    def to_dict(self) -> dict[str, Any]:
        name = self.name

        code: None | str | Unset
        if isinstance(self.code, Unset):
            code = UNSET
        else:
            code = self.code

        enabled = self.enabled


        field_dict: dict[str, Any] = {}

        field_dict.update({
            "name": name,
        })
        if code is not UNSET:
            field_dict["code"] = code
        if enabled is not UNSET:
            field_dict["enabled"] = enabled

        return field_dict



    @classmethod
    def from_dict(cls: type[T], src_dict: Mapping[str, Any]) -> T:
        d = dict(src_dict)
        name = d.pop("name")

        def _parse_code(data: object) -> None | str | Unset:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(None | str | Unset, data)

        code = _parse_code(d.pop("code", UNSET))


        enabled = d.pop("enabled", UNSET)

        authorization_code_request = cls(
            name=name,
            code=code,
            enabled=enabled,
        )

        return authorization_code_request

