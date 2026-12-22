from __future__ import annotations

from collections.abc import Mapping
from typing import Any, TypeVar, BinaryIO, TextIO, TYPE_CHECKING, Generator

from attrs import define as _attrs_define
from attrs import field as _attrs_field

from ..types import UNSET, Unset

from typing import cast






T = TypeVar("T", bound="AccessResponse")



@_attrs_define
class AccessResponse:
    """ What the caller may do: every route under `/api/v1` it may call, as
    `METHOD path` with the route's template (`PUT /users/:username`), by
    the table the API enforces (`route_permissions::ROUTES`). The admin UI
    shows only what this allows (`docs/DEEP_TESTING_2.md` D7a, Q8).

        Attributes:
            admin (bool): The caller is an administrator of some kind (the admin portal).
            platform_admin (bool): The caller is the platform's administrator.
            routes (list[str]): Every route the caller may call.
     """

    admin: bool
    platform_admin: bool
    routes: list[str]
    additional_properties: dict[str, Any] = _attrs_field(init=False, factory=dict)





    def to_dict(self) -> dict[str, Any]:
        admin = self.admin

        platform_admin = self.platform_admin

        routes = self.routes




        field_dict: dict[str, Any] = {}
        field_dict.update(self.additional_properties)
        field_dict.update({
            "admin": admin,
            "platform_admin": platform_admin,
            "routes": routes,
        })

        return field_dict



    @classmethod
    def from_dict(cls: type[T], src_dict: Mapping[str, Any]) -> T:
        d = dict(src_dict)
        admin = d.pop("admin")

        platform_admin = d.pop("platform_admin")

        routes = cast(list[str], d.pop("routes"))


        access_response = cls(
            admin=admin,
            platform_admin=platform_admin,
            routes=routes,
        )


        access_response.additional_properties = d
        return access_response

    @property
    def additional_keys(self) -> list[str]:
        return list(self.additional_properties.keys())

    def __getitem__(self, key: str) -> Any:
        return self.additional_properties[key]

    def __setitem__(self, key: str, value: Any) -> None:
        self.additional_properties[key] = value

    def __delitem__(self, key: str) -> None:
        del self.additional_properties[key]

    def __contains__(self, key: str) -> bool:
        return key in self.additional_properties
