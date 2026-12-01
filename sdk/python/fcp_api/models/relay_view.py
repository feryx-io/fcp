from __future__ import annotations

from collections.abc import Mapping
from typing import Any, TypeVar, BinaryIO, TextIO, TYPE_CHECKING, Generator

from attrs import define as _attrs_define
from attrs import field as _attrs_field

from ..types import UNSET, Unset

from ..models.relay_security import RelaySecurity
from ..types import UNSET, Unset
from typing import cast






T = TypeVar("T", bound="RelayView")



@_attrs_define
class RelayView:
    """ A relay as the API shows it: everything but the password.

        Attributes:
            host (str):
            port (int):
            security (RelaySecurity): How the connection to the relay is protected.
            has_password (bool): A password is kept (it is never returned).
            from_address (str):
            updated_at (str):
            username (None | str | Unset):
            from_name (None | str | Unset):
            reply_to (None | str | Unset):
            updated_by (None | str | Unset):
     """

    host: str
    port: int
    security: RelaySecurity
    has_password: bool
    from_address: str
    updated_at: str
    username: None | str | Unset = UNSET
    from_name: None | str | Unset = UNSET
    reply_to: None | str | Unset = UNSET
    updated_by: None | str | Unset = UNSET
    additional_properties: dict[str, Any] = _attrs_field(init=False, factory=dict)





    def to_dict(self) -> dict[str, Any]:
        host = self.host

        port = self.port

        security = self.security.value

        has_password = self.has_password

        from_address = self.from_address

        updated_at = self.updated_at

        username: None | str | Unset
        if isinstance(self.username, Unset):
            username = UNSET
        else:
            username = self.username

        from_name: None | str | Unset
        if isinstance(self.from_name, Unset):
            from_name = UNSET
        else:
            from_name = self.from_name

        reply_to: None | str | Unset
        if isinstance(self.reply_to, Unset):
            reply_to = UNSET
        else:
            reply_to = self.reply_to

        updated_by: None | str | Unset
        if isinstance(self.updated_by, Unset):
            updated_by = UNSET
        else:
            updated_by = self.updated_by


        field_dict: dict[str, Any] = {}
        field_dict.update(self.additional_properties)
        field_dict.update({
            "host": host,
            "port": port,
            "security": security,
            "has_password": has_password,
            "from_address": from_address,
            "updated_at": updated_at,
        })
        if username is not UNSET:
            field_dict["username"] = username
        if from_name is not UNSET:
            field_dict["from_name"] = from_name
        if reply_to is not UNSET:
            field_dict["reply_to"] = reply_to
        if updated_by is not UNSET:
            field_dict["updated_by"] = updated_by

        return field_dict



    @classmethod
    def from_dict(cls: type[T], src_dict: Mapping[str, Any]) -> T:
        d = dict(src_dict)
        host = d.pop("host")

        port = d.pop("port")

        security = RelaySecurity(d.pop("security"))




        has_password = d.pop("has_password")

        from_address = d.pop("from_address")

        updated_at = d.pop("updated_at")

        def _parse_username(data: object) -> None | str | Unset:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(None | str | Unset, data)

        username = _parse_username(d.pop("username", UNSET))


        def _parse_from_name(data: object) -> None | str | Unset:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(None | str | Unset, data)

        from_name = _parse_from_name(d.pop("from_name", UNSET))


        def _parse_reply_to(data: object) -> None | str | Unset:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(None | str | Unset, data)

        reply_to = _parse_reply_to(d.pop("reply_to", UNSET))


        def _parse_updated_by(data: object) -> None | str | Unset:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(None | str | Unset, data)

        updated_by = _parse_updated_by(d.pop("updated_by", UNSET))


        relay_view = cls(
            host=host,
            port=port,
            security=security,
            has_password=has_password,
            from_address=from_address,
            updated_at=updated_at,
            username=username,
            from_name=from_name,
            reply_to=reply_to,
            updated_by=updated_by,
        )


        relay_view.additional_properties = d
        return relay_view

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
