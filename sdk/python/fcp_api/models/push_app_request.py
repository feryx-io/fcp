from __future__ import annotations

from collections.abc import Mapping
from typing import Any, TypeVar, BinaryIO, TextIO, TYPE_CHECKING, Generator

from attrs import define as _attrs_define
from attrs import field as _attrs_field

from ..types import UNSET, Unset

from ..models.push_provider import PushProvider
from ..types import UNSET, Unset
from typing import cast






T = TypeVar("T", bound="PushAppRequest")



@_attrs_define
class PushAppRequest:
    """ A push app, whole: a `PUT` replaces it, keeping its secret when
    `secret` is left out.

        Attributes:
            provider (PushProvider): `apns`, `fcm` or `relay`.
            team_id (None | str | Unset):
            key_id (None | str | Unset):
            topics (list[str] | None | Unset):
            sandbox (bool | None | Unset):
            project_id (None | str | Unset):
            url (None | str | Unset):
            endpoint (None | str | Unset):
            secret (None | str | Unset): APNs: the `.p8` key; FCM: the service account's JSON; relay: the
                link's push token. Written, never returned; on a `PUT`, left out
                keeps the one there, and an empty string clears it.
     """

    provider: PushProvider
    team_id: None | str | Unset = UNSET
    key_id: None | str | Unset = UNSET
    topics: list[str] | None | Unset = UNSET
    sandbox: bool | None | Unset = UNSET
    project_id: None | str | Unset = UNSET
    url: None | str | Unset = UNSET
    endpoint: None | str | Unset = UNSET
    secret: None | str | Unset = UNSET





    def to_dict(self) -> dict[str, Any]:
        provider = self.provider.value

        team_id: None | str | Unset
        if isinstance(self.team_id, Unset):
            team_id = UNSET
        else:
            team_id = self.team_id

        key_id: None | str | Unset
        if isinstance(self.key_id, Unset):
            key_id = UNSET
        else:
            key_id = self.key_id

        topics: list[str] | None | Unset
        if isinstance(self.topics, Unset):
            topics = UNSET
        elif isinstance(self.topics, list):
            topics = self.topics


        else:
            topics = self.topics

        sandbox: bool | None | Unset
        if isinstance(self.sandbox, Unset):
            sandbox = UNSET
        else:
            sandbox = self.sandbox

        project_id: None | str | Unset
        if isinstance(self.project_id, Unset):
            project_id = UNSET
        else:
            project_id = self.project_id

        url: None | str | Unset
        if isinstance(self.url, Unset):
            url = UNSET
        else:
            url = self.url

        endpoint: None | str | Unset
        if isinstance(self.endpoint, Unset):
            endpoint = UNSET
        else:
            endpoint = self.endpoint

        secret: None | str | Unset
        if isinstance(self.secret, Unset):
            secret = UNSET
        else:
            secret = self.secret


        field_dict: dict[str, Any] = {}

        field_dict.update({
            "provider": provider,
        })
        if team_id is not UNSET:
            field_dict["team_id"] = team_id
        if key_id is not UNSET:
            field_dict["key_id"] = key_id
        if topics is not UNSET:
            field_dict["topics"] = topics
        if sandbox is not UNSET:
            field_dict["sandbox"] = sandbox
        if project_id is not UNSET:
            field_dict["project_id"] = project_id
        if url is not UNSET:
            field_dict["url"] = url
        if endpoint is not UNSET:
            field_dict["endpoint"] = endpoint
        if secret is not UNSET:
            field_dict["secret"] = secret

        return field_dict



    @classmethod
    def from_dict(cls: type[T], src_dict: Mapping[str, Any]) -> T:
        d = dict(src_dict)
        provider = PushProvider(d.pop("provider"))




        def _parse_team_id(data: object) -> None | str | Unset:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(None | str | Unset, data)

        team_id = _parse_team_id(d.pop("team_id", UNSET))


        def _parse_key_id(data: object) -> None | str | Unset:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(None | str | Unset, data)

        key_id = _parse_key_id(d.pop("key_id", UNSET))


        def _parse_topics(data: object) -> list[str] | None | Unset:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            try:
                if not isinstance(data, list):
                    raise TypeError()
                topics_type_0 = cast(list[str], data)

                return topics_type_0
            except (TypeError, ValueError, AttributeError, KeyError):
                pass
            return cast(list[str] | None | Unset, data)

        topics = _parse_topics(d.pop("topics", UNSET))


        def _parse_sandbox(data: object) -> bool | None | Unset:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(bool | None | Unset, data)

        sandbox = _parse_sandbox(d.pop("sandbox", UNSET))


        def _parse_project_id(data: object) -> None | str | Unset:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(None | str | Unset, data)

        project_id = _parse_project_id(d.pop("project_id", UNSET))


        def _parse_url(data: object) -> None | str | Unset:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(None | str | Unset, data)

        url = _parse_url(d.pop("url", UNSET))


        def _parse_endpoint(data: object) -> None | str | Unset:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(None | str | Unset, data)

        endpoint = _parse_endpoint(d.pop("endpoint", UNSET))


        def _parse_secret(data: object) -> None | str | Unset:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(None | str | Unset, data)

        secret = _parse_secret(d.pop("secret", UNSET))


        push_app_request = cls(
            provider=provider,
            team_id=team_id,
            key_id=key_id,
            topics=topics,
            sandbox=sandbox,
            project_id=project_id,
            url=url,
            endpoint=endpoint,
            secret=secret,
        )

        return push_app_request

