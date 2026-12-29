from __future__ import annotations

from collections.abc import Mapping
from typing import Any, TypeVar, BinaryIO, TextIO, TYPE_CHECKING, Generator

from attrs import define as _attrs_define
from attrs import field as _attrs_field

from ..types import UNSET, Unset

from ..models.siprec_srtp import SiprecSrtp
from ..types import UNSET, Unset
from typing import cast






T = TypeVar("T", bound="SiprecServerRequest")



@_attrs_define
class SiprecServerRequest:
    """ A recording server, whole: a `PUT` replaces it.

        Attributes:
            name (str):
            uri (str): `sip:` or `sips:`.
            enabled (bool | None | Unset): Default true.
            priority (int | None | Unset): Lower is tried first. Default 1.
            required (bool | None | Unset): End a call recorded to SIPREC when no server takes it (fail
                closed). Default false: the call goes on unrecorded.
            srtp (None | SiprecSrtp | Unset):
            offered (bool | None | Unset): A platform server's: offer it to tenants, whose calls are recorded
                to it after their own servers. Default false. Refused on a tenant's
                server.
            username (None | str | Unset): The digest account the server challenges for; absent or empty, none.
            password (None | str | Unset): Absent or null: keep the password there is; empty: no password.
                Never returned.
     """

    name: str
    uri: str
    enabled: bool | None | Unset = UNSET
    priority: int | None | Unset = UNSET
    required: bool | None | Unset = UNSET
    srtp: None | SiprecSrtp | Unset = UNSET
    offered: bool | None | Unset = UNSET
    username: None | str | Unset = UNSET
    password: None | str | Unset = UNSET





    def to_dict(self) -> dict[str, Any]:
        name = self.name

        uri = self.uri

        enabled: bool | None | Unset
        if isinstance(self.enabled, Unset):
            enabled = UNSET
        else:
            enabled = self.enabled

        priority: int | None | Unset
        if isinstance(self.priority, Unset):
            priority = UNSET
        else:
            priority = self.priority

        required: bool | None | Unset
        if isinstance(self.required, Unset):
            required = UNSET
        else:
            required = self.required

        srtp: None | str | Unset
        if isinstance(self.srtp, Unset):
            srtp = UNSET
        elif isinstance(self.srtp, SiprecSrtp):
            srtp = self.srtp.value
        else:
            srtp = self.srtp

        offered: bool | None | Unset
        if isinstance(self.offered, Unset):
            offered = UNSET
        else:
            offered = self.offered

        username: None | str | Unset
        if isinstance(self.username, Unset):
            username = UNSET
        else:
            username = self.username

        password: None | str | Unset
        if isinstance(self.password, Unset):
            password = UNSET
        else:
            password = self.password


        field_dict: dict[str, Any] = {}

        field_dict.update({
            "name": name,
            "uri": uri,
        })
        if enabled is not UNSET:
            field_dict["enabled"] = enabled
        if priority is not UNSET:
            field_dict["priority"] = priority
        if required is not UNSET:
            field_dict["required"] = required
        if srtp is not UNSET:
            field_dict["srtp"] = srtp
        if offered is not UNSET:
            field_dict["offered"] = offered
        if username is not UNSET:
            field_dict["username"] = username
        if password is not UNSET:
            field_dict["password"] = password

        return field_dict



    @classmethod
    def from_dict(cls: type[T], src_dict: Mapping[str, Any]) -> T:
        d = dict(src_dict)
        name = d.pop("name")

        uri = d.pop("uri")

        def _parse_enabled(data: object) -> bool | None | Unset:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(bool | None | Unset, data)

        enabled = _parse_enabled(d.pop("enabled", UNSET))


        def _parse_priority(data: object) -> int | None | Unset:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(int | None | Unset, data)

        priority = _parse_priority(d.pop("priority", UNSET))


        def _parse_required(data: object) -> bool | None | Unset:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(bool | None | Unset, data)

        required = _parse_required(d.pop("required", UNSET))


        def _parse_srtp(data: object) -> None | SiprecSrtp | Unset:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            try:
                if not isinstance(data, str):
                    raise TypeError()
                srtp_type_0 = SiprecSrtp(data)



                return srtp_type_0
            except (TypeError, ValueError, AttributeError, KeyError):
                pass
            return cast(None | SiprecSrtp | Unset, data)

        srtp = _parse_srtp(d.pop("srtp", UNSET))


        def _parse_offered(data: object) -> bool | None | Unset:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(bool | None | Unset, data)

        offered = _parse_offered(d.pop("offered", UNSET))


        def _parse_username(data: object) -> None | str | Unset:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(None | str | Unset, data)

        username = _parse_username(d.pop("username", UNSET))


        def _parse_password(data: object) -> None | str | Unset:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(None | str | Unset, data)

        password = _parse_password(d.pop("password", UNSET))


        siprec_server_request = cls(
            name=name,
            uri=uri,
            enabled=enabled,
            priority=priority,
            required=required,
            srtp=srtp,
            offered=offered,
            username=username,
            password=password,
        )

        return siprec_server_request

